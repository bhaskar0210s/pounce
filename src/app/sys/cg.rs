//! CoreFoundation and CoreGraphics: geometry, an owning handle for CF objects, constant strings,
//! and the bitmap and context calls the views' drawing uses.

use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

pub const fn point(x: f64, y: f64) -> CGPoint {
    CGPoint { x, y }
}

pub const fn size(width: f64, height: f64) -> CGSize {
    CGSize { width, height }
}

pub const fn rect(x: f64, y: f64, width: f64, height: f64) -> CGRect {
    CGRect { origin: CGPoint { x, y }, size: CGSize { width, height } }
}

pub const ZERO_RECT: CGRect = rect(0.0, 0.0, 0.0, 0.0);

impl CGRect {
    pub fn min_x(&self) -> f64 {
        self.origin.x
    }
    pub fn max_x(&self) -> f64 {
        self.origin.x + self.size.width
    }
    pub fn mid_x(&self) -> f64 {
        self.origin.x + self.size.width / 2.0
    }
    pub fn min_y(&self) -> f64 {
        self.origin.y
    }
    pub fn max_y(&self) -> f64 {
        self.origin.y + self.size.height
    }
    pub fn mid_y(&self) -> f64 {
        self.origin.y + self.size.height / 2.0
    }

    /// Like NSInsetRect.
    pub fn inset(&self, dx: f64, dy: f64) -> CGRect {
        rect(self.origin.x + dx, self.origin.y + dy, self.size.width - 2.0 * dx, self.size.height - 2.0 * dy)
    }

    /// Like NSPointInRect in a flipped view: the minimum edges are inside, the maximum edges not.
    pub fn contains(&self, p: CGPoint) -> bool {
        p.x >= self.min_x() && p.x < self.max_x() && p.y >= self.min_y() && p.y < self.max_y()
    }

    /// Like offsetBy(dx:dy:).
    pub fn offset(&self, dx: f64, dy: f64) -> CGRect {
        rect(self.origin.x + dx, self.origin.y + dy, self.size.width, self.size.height)
    }
}

#[repr(C)]
pub struct CFString {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CGColorSpace {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CGContext {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CGImage {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CGPath {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CGAffineTransform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

pub const IDENTITY: CGAffineTransform = CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

/// Owning handle for a CoreFoundation-style object (CF and CG types); may be null.
pub struct CFRef<T>(*mut T);

impl<T> CFRef<T> {
    /// Takes over a +1 reference, from a Create or Copy function.
    ///
    /// # Safety
    /// `object` must be null or a CF object the caller owns.
    pub unsafe fn adopt(object: *mut T) -> CFRef<T> {
        CFRef(object)
    }

    pub fn get(&self) -> *mut T {
        self.0
    }

    pub fn is_null(&self) -> bool {
        self.0.is_null()
    }

    /// Gives up ownership without releasing.
    pub fn into_raw(self) -> *mut T {
        let object = self.0;
        core::mem::forget(self);
        object
    }
}

impl<T> Drop for CFRef<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0.cast()) }
        }
    }
}

/// A CFString made once and kept for good, like `CFSTR("…")`.
pub struct CFStrCache {
    text: &'static str,
    string: AtomicPtr<CFString>,
}

impl CFStrCache {
    pub const fn new(text: &'static str) -> CFStrCache {
        CFStrCache { text, string: AtomicPtr::new(ptr::null_mut()) }
    }

    #[inline(always)]
    pub fn get(&self) -> *mut CFString {
        let string = self.string.load(Ordering::Relaxed);
        if string.is_null() { self.create() } else { string }
    }

    #[cold]
    #[inline(never)]
    fn create(&self) -> *mut CFString {
        let string = cf_string(self.text).into_raw(); // kept for good
        self.string.store(string, Ordering::Relaxed);
        string
    }
}

/// `cfstr!("key")`: a constant CFString.
macro_rules! cfstr {
    ($text:expr) => {{
        static CACHE: $crate::sys::cg::CFStrCache = $crate::sys::cg::CFStrCache::new($text);
        CACHE.get()
    }};
}

/// `nsstr!("text")`: a constant NSString (a CFString, toll-free bridged).
macro_rules! nsstr {
    ($text:expr) => {
        cfstr!($text) as $crate::sys::objc::Id
    };
}

/// A new CFString holding `text`.
pub fn cf_string(text: &str) -> CFRef<CFString> {
    unsafe {
        CFRef::adopt(CFStringCreateWithBytes(ptr::null(), text.as_ptr(), text.len() as isize, K_CF_STRING_ENCODING_UTF8, 0))
    }
}

pub const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
/// kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Host
pub const BITMAP_PREMULTIPLIED_FIRST_32_HOST: u32 = 2 | 8192;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFRelease(cf: *const c_void);
    pub fn CFStringCreateWithBytes(
        allocator: *const c_void,
        bytes: *const u8,
        length: isize,
        encoding: u32,
        external: u8,
    ) -> *mut CFString;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGColorSpaceCreateWithName(name: *const CFString) -> *mut CGColorSpace;
    pub static kCGColorSpaceSRGB: *const CFString;
    pub fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *mut CGColorSpace,
        bitmap_info: u32,
    ) -> *mut CGContext;
    pub fn CGBitmapContextCreateImage(context: *mut CGContext) -> *mut CGImage;
    pub fn CGContextScaleCTM(context: *mut CGContext, sx: f64, sy: f64);
    pub fn CGContextTranslateCTM(context: *mut CGContext, tx: f64, ty: f64);
    pub fn CGContextSaveGState(context: *mut CGContext);
    pub fn CGContextRestoreGState(context: *mut CGContext);
    pub fn CGContextSetShouldSmoothFonts(context: *mut CGContext, should: bool);
    pub fn CGContextSetAlpha(context: *mut CGContext, alpha: f64);
}
