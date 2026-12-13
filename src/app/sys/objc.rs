//! A small Objective-C runtime layer: message sends whose signature is spelled
//! out at the call site, owned object handles, autorelease pools, classes
//! defined at run time, and blocks.
//!
//! `msg!` is unsafe to use: the caller vouches that the receiver understands
//! the selector with exactly the argument types given and the result type
//! expected. Integers passed to AppKit must have their exact C width (`isize`
//! for NSInteger, `usize` for NSUInteger, `f64` for CGFloat, `bool` for BOOL).

use core::cell::Cell;
use core::ffi::{CStr, c_char, c_void};
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicPtr, Ordering};

#[repr(C)]
pub struct Object {
    _private: [u8; 0],
}

/// An object pointer (`id`, also used for classes); may be nil.
pub type Id = *mut Object;
/// A selector (`SEL`).
pub type Sel = *const c_void;
pub const NIL: Id = ptr::null_mut();

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_msgSend();
    fn objc_msgSendSuper();
    fn objc_getClass(name: *const c_char) -> Id;
    fn objc_getProtocol(name: *const c_char) -> *mut c_void;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_retain(obj: Id) -> Id;
    fn objc_release(obj: Id);
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
    fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra_bytes: usize) -> Id;
    fn objc_registerClassPair(class: Id);
    fn class_addMethod(class: Id, name: Sel, imp: *const c_void, types: *const c_char) -> bool;
    fn class_addIvar(class: Id, name: *const c_char, size: usize, alignment: u8, types: *const c_char) -> bool;
    fn class_addProtocol(class: Id, protocol: *mut c_void) -> bool;
    fn class_getInstanceVariable(class: Id, name: *const c_char) -> *mut c_void;
    fn ivar_getOffset(ivar: *mut c_void) -> isize;
    fn objc_initWeak(location: *mut Id, obj: Id) -> Id;
    fn objc_loadWeakRetained(location: *mut Id) -> Id;
    fn objc_destroyWeak(location: *mut Id);
}

// From libSystem's blocks runtime.
#[link(name = "System")]
unsafe extern "C" {
    static _NSConcreteStackBlock: u8;
}

// ---------------------------------------------------------------------------
// Message sending

#[repr(C)]
pub struct Super {
    receiver: Id,
    class: Id,
}

/// The arguments of a message, as a tuple.
pub trait Args {
    /// # Safety
    /// `receiver` must implement `sel` with these argument types returning `R`.
    unsafe fn send<R>(self, receiver: Id, sel: Sel) -> R;
    /// Sends to the implementation in `superclass` (a `[super …]` call).
    ///
    /// # Safety
    /// As for `send`.
    unsafe fn send_super<R>(self, receiver: Id, superclass: Id, sel: Sel) -> R;
}

macro_rules! impl_args {
    ($($t:ident $v:ident),*) => {
        impl<$($t),*> Args for ($($t,)*) {
            #[inline(always)]
            unsafe fn send<R>(self, receiver: Id, sel: Sel) -> R {
                let ($($v,)*) = self;
                // On arm64 objc_msgSend leaves the argument registers untouched
                // and jumps to the method, so it can stand in for any signature.
                unsafe {
                    let f: unsafe extern "C" fn(Id, Sel $(, $t)*) -> R =
                        core::mem::transmute(objc_msgSend as unsafe extern "C" fn());
                    f(receiver, sel $(, $v)*)
                }
            }

            #[inline(always)]
            unsafe fn send_super<R>(self, receiver: Id, superclass: Id, sel: Sel) -> R {
                let ($($v,)*) = self;
                let target = Super { receiver, class: superclass };
                unsafe {
                    let f: unsafe extern "C" fn(*const Super, Sel $(, $t)*) -> R =
                        core::mem::transmute(objc_msgSendSuper as unsafe extern "C" fn());
                    f(&target, sel $(, $v)*)
                }
            }
        }
    };
}

impl_args!();
impl_args!(A a);
impl_args!(A a, B b);
impl_args!(A a, B b, C c);
impl_args!(A a, B b, C c, D d);
impl_args!(A a, B b, C c, D d, E e);
impl_args!(A a, B b, C c, D d, E e, F f);
impl_args!(A a, B b, C c, D d, E e, F f, G g);
impl_args!(A a, B b, C c, D d, E e, F f, G g, H h);
impl_args!(A a, B b, C c, D d, E e, F f, G g, H h, I i);
impl_args!(A a, B b, C c, D d, E e, F f, G g, H h, I i, J j);
impl_args!(A a, B b, C c, D d, E e, F f, G g, H h, I i, J j, K k);

/// Anything that can receive a message.
pub trait AsId {
    fn as_id(&self) -> Id;
}

impl AsId for Id {
    fn as_id(&self) -> Id {
        *self
    }
}

impl AsId for Obj {
    fn as_id(&self) -> Id {
        self.0.as_ptr()
    }
}

impl<T: AsId> AsId for &T {
    fn as_id(&self) -> Id {
        (**self).as_id()
    }
}

/// A selector registered on first use.
pub struct SelCache {
    name: &'static str, // NUL-terminated
    sel: AtomicPtr<c_void>,
}

impl SelCache {
    pub const fn new(name: &'static str) -> SelCache {
        SelCache { name, sel: AtomicPtr::new(ptr::null_mut()) }
    }

    #[inline(always)]
    pub fn get(&self) -> Sel {
        let sel = self.sel.load(Ordering::Relaxed);
        if sel.is_null() { self.register() } else { sel }
    }

    #[cold]
    #[inline(never)]
    fn register(&self) -> Sel {
        let sel = unsafe { sel_registerName(self.name.as_ptr().cast()) };
        self.sel.store(sel.cast_mut(), Ordering::Relaxed);
        sel
    }
}

/// A class looked up on first use.
pub struct ClassCache {
    name: &'static str, // NUL-terminated
    class: AtomicPtr<Object>,
}

impl ClassCache {
    pub const fn new(name: &'static str) -> ClassCache {
        ClassCache { name, class: AtomicPtr::new(ptr::null_mut()) }
    }

    #[inline(always)]
    pub fn get(&self) -> Id {
        let class = self.class.load(Ordering::Relaxed);
        if class.is_null() { self.lookup() } else { class }
    }

    #[cold]
    #[inline(never)]
    fn lookup(&self) -> Id {
        let class = unsafe { objc_getClass(self.name.as_ptr().cast()) };
        self.class.store(class, Ordering::Relaxed);
        class
    }
}

/// `sel!("setTitle:")`: a cached selector.
macro_rules! sel {
    ($name:expr) => {{
        static CACHE: $crate::sys::objc::SelCache = $crate::sys::objc::SelCache::new(concat!($name, "\0"));
        CACHE.get()
    }};
}

/// `cls!(NSApplication)`: a cached class.
macro_rules! cls {
    ($name:ident) => {{
        static CACHE: $crate::sys::objc::ClassCache =
            $crate::sys::objc::ClassCache::new(concat!(stringify!($name), "\0"));
        CACHE.get()
    }};
}

/// `msg![obj, selector]` or `msg![obj, part: arg, part: arg]`: sends a message
/// and returns whatever type the context expects. Unsafe; see the module notes.
macro_rules! msg {
    ($obj:expr, $name:ident) => {
        $crate::sys::objc::Args::send((), $crate::sys::objc::AsId::as_id(&$obj), sel!(stringify!($name)))
    };
    ($obj:expr, $($name:ident : $arg:expr),+ $(,)?) => {
        $crate::sys::objc::Args::send(
            ($($arg,)+),
            $crate::sys::objc::AsId::as_id(&$obj),
            sel!(concat!($(stringify!($name), ":"),+)),
        )
    };
}

/// `msg!` for methods that return an object.
#[allow(unused_macros)]
macro_rules! id {
    ($($t:tt)*) => {{
        let object: $crate::sys::objc::Id = msg!($($t)*);
        object
    }};
}

/// `msg!` for methods that return nothing.
macro_rules! call {
    ($($t:tt)*) => {{
        let () = msg!($($t)*);
    }};
}

/// `[super …]` from inside a method of a class defined here.
macro_rules! call_super {
    ($obj:expr, $superclass:expr, $name:ident) => {{
        let () = unsafe { $crate::sys::objc::Args::send_super((), $obj, $superclass, sel!(stringify!($name))) };
    }};
}

/// `[super …]` with arguments and a result, from inside a method of a class defined here.
macro_rules! msg_super {
    ($obj:expr, $superclass:expr, $name:ident) => {
        unsafe { $crate::sys::objc::Args::send_super((), $obj, $superclass, sel!(stringify!($name))) }
    };
    ($obj:expr, $superclass:expr, $($name:ident : $arg:expr),+ $(,)?) => {
        unsafe {
            $crate::sys::objc::Args::send_super(
                ($($arg,)+),
                $obj,
                $superclass,
                sel!(concat!($(stringify!($name), ":"),+)),
            )
        }
    };
}

// ---------------------------------------------------------------------------
// Ownership

/// An owned (+1) reference to an object, released when dropped.
#[repr(transparent)]
pub struct Obj(NonNull<Object>);

impl Obj {
    /// Takes over a +1 reference (from alloc/init, new or copy). None for nil.
    ///
    /// # Safety
    /// `id` must be nil or an object the caller owns.
    pub unsafe fn from_owned(id: Id) -> Option<Obj> {
        NonNull::new(id).map(Obj)
    }

    /// Retains an object the caller doesn't own. None for nil.
    ///
    /// # Safety
    /// `id` must be nil or a live object.
    pub unsafe fn from_borrowed(id: Id) -> Option<Obj> {
        NonNull::new(unsafe { objc_retain(id) }).map(Obj)
    }

    pub fn id(&self) -> Id {
        self.0.as_ptr()
    }

    /// Hands the reference to the autorelease pool, for a method that returns the object without
    /// giving it away: it stays alive until the pool drains.
    pub fn autorelease(self) -> Id {
        let id = self.id();
        core::mem::forget(self);
        unsafe { msg![id, autorelease] }
    }
}

impl Clone for Obj {
    fn clone(&self) -> Obj {
        unsafe { objc_retain(self.id()) };
        Obj(self.0)
    }
}

impl Drop for Obj {
    fn drop(&mut self) {
        unsafe { objc_release(self.id()) }
    }
}

/// A replaceable, possibly nil, owned object reference. Callbacks may read it
/// while other code replaces it, so it hands out plain (+0) pointers.
pub struct ObjCell(Cell<Id>);

impl ObjCell {
    pub const fn new() -> ObjCell {
        ObjCell(Cell::new(NIL))
    }

    pub fn get(&self) -> Id {
        self.0.get()
    }

    pub fn is_nil(&self) -> bool {
        self.0.get().is_null()
    }

    /// Stores `obj` and releases the previous object, if any.
    pub fn set(&self, obj: Option<Obj>) {
        let new = match obj {
            Some(obj) => {
                let id = obj.id();
                core::mem::forget(obj);
                id
            }
            None => NIL,
        };
        let old = self.0.replace(new);
        if !old.is_null() {
            unsafe { objc_release(old) }
        }
    }

    pub fn take(&self) -> Option<Obj> {
        unsafe { Obj::from_owned(self.0.replace(NIL)) }
    }
}

impl Drop for ObjCell {
    fn drop(&mut self) {
        self.set(None);
    }
}

/// A weak reference: it never keeps its object alive and reads nil once the object is gone. Load
/// it only on the thread that owns the object (the main thread, for views).
pub struct WeakObj(alloc::boxed::Box<Cell<Id>>);

// Moved into work for the main queue; loaded only there.
unsafe impl Send for WeakObj {}

impl WeakObj {
    pub fn new(obj: Id) -> WeakObj {
        let slot = alloc::boxed::Box::new(Cell::new(NIL));
        unsafe { objc_initWeak(slot.as_ptr(), obj) };
        WeakObj(slot)
    }

    /// The object, retained, if it still exists.
    pub fn load(&self) -> Option<Obj> {
        unsafe { Obj::from_owned(objc_loadWeakRetained(self.0.as_ptr())) }
    }
}

impl Drop for WeakObj {
    fn drop(&mut self) {
        unsafe { objc_destroyWeak(self.0.as_ptr()) }
    }
}

/// An autorelease pool, drained when dropped.
pub struct Pool(*mut c_void);

impl Pool {
    pub fn new() -> Pool {
        Pool(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}

// ---------------------------------------------------------------------------
// Classes

/// A class being defined at run time.
pub struct ClassDecl(Id);

impl ClassDecl {
    pub fn new(name: &CStr, superclass: Id) -> ClassDecl {
        let class = unsafe { objc_allocateClassPair(superclass, name.as_ptr(), 0) };
        if class.is_null() {
            unsafe { pounce::os::abort() }
        }
        ClassDecl(class)
    }

    /// Adds (or overrides) a method. `types` is its type encoding, e.g. `c"v@:@"`.
    ///
    /// # Safety
    /// `imp` must be an `extern "C" fn(Id, Sel, …)` matching `types`.
    pub unsafe fn method(&mut self, name: Sel, imp: *const c_void, types: &CStr) {
        unsafe { class_addMethod(self.0, name, imp, types.as_ptr()) };
    }

    /// Adds an instance variable of type `T`; read it with `ivar_offset`.
    pub fn ivar<T>(&mut self, name: &CStr, types: &CStr) {
        let align = core::mem::align_of::<T>().trailing_zeros() as u8;
        unsafe { class_addIvar(self.0, name.as_ptr(), core::mem::size_of::<T>(), align, types.as_ptr()) };
    }

    pub fn protocol(&mut self, name: &CStr) {
        let protocol = unsafe { objc_getProtocol(name.as_ptr()) };
        if !protocol.is_null() {
            unsafe { class_addProtocol(self.0, protocol) };
        }
    }

    pub fn register(self) -> Id {
        unsafe { objc_registerClassPair(self.0) };
        self.0
    }
}

/// Byte offset of an instance variable added with `ClassDecl::ivar`.
pub fn ivar_offset(class: Id, name: &CStr) -> isize {
    unsafe { ivar_getOffset(class_getInstanceVariable(class, name.as_ptr())) }
}

// ---------------------------------------------------------------------------
// Blocks

#[repr(C)]
pub struct BlockDescriptor {
    reserved: usize,
    size: usize,
}

/// A block literal capturing a plain value `T`, which the blocks runtime copies bit for bit when
/// it moves the block to the heap (so `T` must not own anything). Its invoke function receives
/// the block itself as the first argument; `captured` reads the value.
#[repr(C)]
pub struct Block<T: Copy> {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: *const c_void,
    descriptor: *const BlockDescriptor,
    captured: T,
}

impl<T: Copy> Block<T> {
    const DESCRIPTOR: BlockDescriptor = BlockDescriptor { reserved: 0, size: core::mem::size_of::<Self>() };

    /// A block for a call that runs it before returning, or that copies it (APIs that keep a
    /// block copy it to the heap and release that copy when done).
    pub fn on_stack(invoke: *const c_void, captured: T) -> Block<T> {
        Block {
            isa: &raw const _NSConcreteStackBlock as *const c_void,
            flags: 0,
            reserved: 0,
            invoke,
            descriptor: &Self::DESCRIPTOR,
            captured,
        }
    }

    /// The value captured by `block`, the first argument of an invoke function.
    ///
    /// # Safety
    /// `block` must be a block made here with this `T`.
    pub unsafe fn captured(block: *const Block<T>) -> T {
        unsafe { (*block).captured }
    }

    pub fn as_id(&self) -> Id {
        (self as *const Block<T>).cast_mut().cast()
    }
}

#[link(name = "System")]
unsafe extern "C" {
    pub fn _Block_release(block: *const c_void);
}

/// Calls a block that takes one integer argument, such as a completion handler AppKit passes in.
///
/// # Safety
/// `block` must be a block whose signature is `void (^)(NSUInteger)`.
pub unsafe fn call_block_usize(block: Id, arg: usize) {
    if block.is_null() {
        return;
    }
    unsafe {
        let invoke = *(block as *const *const c_void).add(2);
        let f: unsafe extern "C" fn(Id, usize) = core::mem::transmute(invoke);
        f(block, arg);
    }
}

// ---------------------------------------------------------------------------
// Strings

/// A new NSString holding `s`.
pub fn ns_string(s: &str) -> Obj {
    unsafe {
        let alloc: Id = msg![cls!(NSString), alloc];
        let string: Id =
            msg![alloc, initWithBytes: s.as_ptr(), length: s.len(), encoding: super::appkit::NS_UTF8_STRING_ENCODING];
        match Obj::from_owned(string) {
            Some(string) => string,
            None => pounce::os::abort(),
        }
    }
}

/// The contents of an NSString (nil gives an empty string).
pub fn rust_string(string: Id) -> alloc::string::String {
    if string.is_null() {
        return alloc::string::String::new();
    }
    let utf8: *const c_char = unsafe { msg![string, UTF8String] };
    if utf8.is_null() {
        return alloc::string::String::new();
    }
    let bytes = unsafe { CStr::from_ptr(utf8) }.to_bytes();
    alloc::string::String::from(core::str::from_utf8(bytes).unwrap_or(""))
}
