//! The C halves of the frameworks Pounce uses besides AppKit: Carbon (the global shortcut and
//! keyboard layouts), Core Text, Core Graphics, IOSurface and Core Foundation.

use core::ffi::c_void;

use super::cg::{CFString, CGAffineTransform, CGColorSpace, CGContext, CGImage, CGPath, CGPoint, CGRect};
use super::objc::Id;

pub type CFTypeRef = *const c_void;
pub type OSStatus = i32;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFRange {
    pub location: isize,
    pub length: isize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EventTypeSpec {
    pub event_class: u32,
    pub event_kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EventHotKeyID {
    pub signature: u32,
    pub id: u32,
}

#[repr(C)]
pub struct CFDictionaryCallBacks {
    _private: [u8; 0],
}

pub type EventHandler = unsafe extern "C" fn(call: *mut c_void, event: *mut c_void, data: *mut c_void) -> OSStatus;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub static kCFTypeDictionaryKeyCallBacks: CFDictionaryCallBacks;
    pub static kCFTypeDictionaryValueCallBacks: CFDictionaryCallBacks;
    pub static kCFBooleanTrue: CFTypeRef;
    pub static kCFBooleanFalse: CFTypeRef;

    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> bool;
    pub fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        count: isize,
        key_callbacks: *const CFDictionaryCallBacks,
        value_callbacks: *const CFDictionaryCallBacks,
    ) -> *mut c_void;
    pub fn CFDictionaryGetValue(dictionary: *const c_void, key: CFTypeRef) -> CFTypeRef;
    pub fn CFNumberCreate(allocator: *const c_void, kind: isize, value: *const c_void) -> *mut c_void;
    pub fn CFNumberGetValue(number: CFTypeRef, kind: isize, value: *mut c_void) -> bool;
    pub fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> *mut c_void;
    pub fn CFDataCreateWithBytesNoCopy(
        allocator: *const c_void,
        bytes: *const u8,
        length: isize,
        deallocator: *const c_void,
    ) -> *mut c_void;
    pub fn CFDataCreateMutable(allocator: *const c_void, capacity: isize) -> *mut c_void;
    pub fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
    pub fn CFDataGetLength(data: CFTypeRef) -> isize;
    pub fn CFURLCreateFromFileSystemRepresentation(
        allocator: *const c_void,
        path: *const u8,
        length: isize,
        is_directory: bool,
    ) -> *mut c_void;
    pub static kCFAllocatorNull: *const c_void;
}

pub const CF_NUMBER_SINT32_TYPE: isize = 3;
pub const CF_NUMBER_SINT64_TYPE: isize = 4;
pub const CF_NUMBER_DOUBLE_TYPE: isize = 13;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    pub fn GetApplicationEventTarget() -> *mut c_void;
    pub fn InstallEventHandler(
        target: *mut c_void,
        handler: EventHandler,
        count: usize,
        types: *const EventTypeSpec,
        data: *mut c_void,
        out: *mut *mut c_void,
    ) -> OSStatus;
    pub fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: EventHotKeyID,
        target: *mut c_void,
        options: u32,
        out: *mut *mut c_void,
    ) -> OSStatus;
    pub fn UnregisterEventHotKey(hot_key: *mut c_void) -> OSStatus;

    pub static kTISPropertyInputSourceType: *const CFString;
    pub static kTISPropertyUnicodeKeyLayoutData: *const CFString;
    pub static kTISTypeKeyboardInputMode: *const CFString;
    pub static kTISTypeKeyboardInputMethodModeEnabled: *const CFString;
    pub static kTISTypeKeyboardInputMethodWithoutModes: *const CFString;
    pub fn TISCopyCurrentKeyboardInputSource() -> *mut c_void;
    pub fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> *mut c_void;
    pub fn TISGetInputSourceProperty(source: *mut c_void, key: *const CFString) -> CFTypeRef;
    pub fn UCKeyTranslate(
        layout: *const u8,
        key_code: u16,
        action: u16,
        modifiers: u32,
        keyboard_type: u32,
        options: u32,
        dead_keys: *mut u32,
        max_length: usize,
        length: *mut usize,
        chars: *mut u16,
    ) -> OSStatus;
    pub fn LMGetKbdType() -> u8;
}

pub const K_EVENT_CLASS_KEYBOARD: u32 = 0x6B65_7962; // 'keyb'
pub const K_EVENT_HOT_KEY_PRESSED: u32 = 5;
pub const CMD_KEY: u32 = 256;
pub const SHIFT_KEY: u32 = 512;
pub const OPTION_KEY: u32 = 2048;
pub const CONTROL_KEY: u32 = 4096;
pub const K_UC_KEY_ACTION_DISPLAY: u16 = 3;
pub const K_UC_KEY_TRANSLATE_NO_DEAD_KEYS_BIT: u32 = 0;

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    pub static kCTForegroundColorFromContextAttributeName: *const CFString;
    pub static kCTUnderlineStyleAttributeName: *const CFString;
    pub fn CTLineCreateWithAttributedString(text: Id) -> *mut c_void;
    pub fn CTLineCreateTruncatedLine(line: *mut c_void, width: f64, kind: u32, token: *mut c_void) -> *mut c_void;
    pub fn CTLineGetTypographicBounds(line: *mut c_void, ascent: *mut f64, descent: *mut f64, leading: *mut f64) -> f64;
    pub fn CTLineDraw(line: *mut c_void, context: *mut CGContext);
    pub fn CTLineGetStringIndexForPosition(line: *mut c_void, position: CGPoint) -> isize;
    pub fn CTLineGetOffsetForStringIndex(line: *mut c_void, index: isize, secondary: *mut f64) -> f64;
}

pub const CT_UNDERLINE_STYLE_SINGLE: i32 = 1;
pub const CT_LINE_TRUNCATION_START: u32 = 0;
pub const CT_LINE_TRUNCATION_END: u32 = 1;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGContextSetTextMatrix(context: *mut CGContext, matrix: CGAffineTransform);
    pub fn CGContextSetTextPosition(context: *mut CGContext, x: f64, y: f64);
    pub fn CGContextSetFillColorWithColor(context: *mut CGContext, color: *const c_void);
    pub fn CGContextAddPath(context: *mut CGContext, path: *const CGPath);
    pub fn CGContextFillPath(context: *mut CGContext);
    pub fn CGContextSetInterpolationQuality(context: *mut CGContext, quality: i32);
    pub fn CGContextDrawImage(context: *mut CGContext, rect: CGRect, image: *mut CGImage);
    pub fn CGPathCreateWithRect(rect: CGRect, transform: *const CGAffineTransform) -> *mut CGPath;
    pub fn CGPathCreateWithRoundedRect(
        rect: CGRect,
        corner_width: f64,
        corner_height: f64,
        transform: *const CGAffineTransform,
    ) -> *mut CGPath;
    pub fn CGImageGetWidth(image: *mut CGImage) -> usize;
    pub fn CGContextClipToRect(context: *mut CGContext, rect: CGRect);
    pub fn CGMainDisplayID() -> u32;
    pub fn CGDisplayIsBuiltin(display: u32) -> bool;
    pub fn CGColorSpaceCopyPropertyList(space: *mut CGColorSpace) -> *mut c_void;
}

pub const K_CF_NOT_FOUND: isize = -1;
pub const K_CT_UNDERLINE_STYLE_SINGLE: isize = 1;
pub const CG_INTERPOLATION_HIGH: i32 = 3;
pub const CG_IMAGE_ALPHA_PREMULTIPLIED_LAST: u32 = 1;
/// kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little
pub const BITMAP_PREMULTIPLIED_FIRST_32_LITTLE: u32 = 2 | 8192;

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    pub static kIOSurfaceWidth: *const CFString;
    pub static kIOSurfaceHeight: *const CFString;
    pub static kIOSurfaceBytesPerElement: *const CFString;
    pub static kIOSurfacePixelFormat: *const CFString;
    pub static kIOSurfaceColorSpace: *const CFString;
    pub fn IOSurfaceCreate(properties: *const c_void) -> *mut c_void;
    pub fn IOSurfaceLock(surface: *mut c_void, options: u32, seed: *mut u32) -> i32;
    pub fn IOSurfaceUnlock(surface: *mut c_void, options: u32, seed: *mut u32) -> i32;
    pub fn IOSurfaceGetBaseAddress(surface: *mut c_void) -> *mut c_void;
    pub fn IOSurfaceGetBytesPerRow(surface: *mut c_void) -> usize;
    pub fn IOSurfaceSetValue(surface: *mut c_void, key: *const CFString, value: CFTypeRef);
}

/// A new CFNumber.
pub fn cf_number_i64(value: i64) -> *mut c_void {
    unsafe { CFNumberCreate(core::ptr::null(), CF_NUMBER_SINT64_TYPE, (&raw const value).cast()) }
}

pub fn cf_number_f64(value: f64) -> *mut c_void {
    unsafe { CFNumberCreate(core::ptr::null(), CF_NUMBER_DOUBLE_TYPE, (&raw const value).cast()) }
}

/// A new CFDictionary from `pairs` (both sides retained by the dictionary).
pub fn cf_dictionary(pairs: &[(CFTypeRef, CFTypeRef)]) -> *mut c_void {
    let mut keys = alloc::vec::Vec::with_capacity(pairs.len());
    let mut values = alloc::vec::Vec::with_capacity(pairs.len());
    for &(k, v) in pairs {
        keys.push(k);
        values.push(v);
    }
    unsafe {
        CFDictionaryCreate(
            core::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            pairs.len() as isize,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        )
    }
}

/// A CFURL for a file path.
pub fn file_url(path: &str) -> *mut c_void {
    unsafe { CFURLCreateFromFileSystemRepresentation(core::ptr::null(), path.as_ptr(), path.len() as isize, false) }
}

/// The bytes of a CFData (or NSData).
///
/// # Safety
/// `data` must be a live CFData, which must outlive the slice.
pub unsafe fn data_bytes<'a>(data: CFTypeRef) -> &'a [u8] {
    unsafe {
        let length = CFDataGetLength(data);
        let bytes = CFDataGetBytePtr(data);
        if bytes.is_null() || length <= 0 { &[] } else { core::slice::from_raw_parts(bytes, length as usize) }
    }
}

