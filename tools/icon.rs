//! Renders Pounce's app icon into an .icns file (see `make icon`): a grid of nine app tiles on a
//! graphite tile, the middle one lifted and lit with an arrow pointing up, the app being launched.

use std::ffi::{CString, c_void};
use std::ptr;

type CGFloat = f64;
type Ref = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: CGFloat,
    y: CGFloat,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: CGFloat,
    height: CGFloat,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

fn rect(x: CGFloat, y: CGFloat, width: CGFloat, height: CGFloat) -> CGRect {
    CGRect { origin: CGPoint { x, y }, size: CGSize { width, height } }
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeArrayCallBacks: c_void;
    fn CFArrayCreate(allocator: Ref, values: *const Ref, count: isize, callbacks: *const c_void) -> Ref;
    fn CFRelease(object: Ref);
    fn CFDataCreateMutable(allocator: Ref, capacity: isize) -> Ref;
    fn CFDataGetBytePtr(data: Ref) -> *const u8;
    fn CFDataGetLength(data: Ref) -> isize;
    fn CFStringCreateWithCString(allocator: Ref, text: *const i8, encoding: u32) -> Ref;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: Ref;
    fn CGColorSpaceCreateWithName(name: Ref) -> Ref;
    fn CGColorCreateSRGB(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) -> Ref;
    fn CGPathCreateMutable() -> Ref;
    fn CGPathMoveToPoint(path: Ref, transform: *const c_void, x: CGFloat, y: CGFloat);
    fn CGPathAddLineToPoint(path: Ref, transform: *const c_void, x: CGFloat, y: CGFloat);
    fn CGPathAddCurveToPoint(
        path: Ref,
        transform: *const c_void,
        cp1x: CGFloat,
        cp1y: CGFloat,
        cp2x: CGFloat,
        cp2y: CGFloat,
        x: CGFloat,
        y: CGFloat,
    );
    fn CGPathCloseSubpath(path: Ref);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: Ref,
        bitmap_info: u32,
    ) -> Ref;
    fn CGBitmapContextCreateImage(context: Ref) -> Ref;
    fn CGContextScaleCTM(context: Ref, sx: CGFloat, sy: CGFloat);
    fn CGContextSaveGState(context: Ref);
    fn CGContextRestoreGState(context: Ref);
    fn CGContextSetShadowWithColor(context: Ref, offset: CGSize, blur: CGFloat, color: Ref);
    fn CGContextAddPath(context: Ref, path: Ref);
    fn CGContextSetFillColorWithColor(context: Ref, color: Ref);
    fn CGContextSetStrokeColorWithColor(context: Ref, color: Ref);
    fn CGContextSetLineWidth(context: Ref, width: CGFloat);
    fn CGContextSetLineCap(context: Ref, cap: i32);
    fn CGContextSetLineJoin(context: Ref, join: i32);
    fn CGContextFillPath(context: Ref);
    fn CGContextStrokePath(context: Ref);
    fn CGContextClip(context: Ref);
    fn CGGradientCreateWithColors(space: Ref, colors: Ref, locations: *const CGFloat) -> Ref;
    fn CGContextDrawLinearGradient(context: Ref, gradient: Ref, start: CGPoint, end: CGPoint, options: u32);
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageDestinationCreateWithData(data: Ref, kind: Ref, count: usize, options: Ref) -> Ref;
    fn CGImageDestinationAddImage(destination: Ref, image: Ref, properties: Ref);
    fn CGImageDestinationFinalize(destination: Ref) -> bool;
}

const IMAGE_ALPHA_PREMULTIPLIED_LAST: u32 = 1;
const LINE_CAP_ROUND: i32 = 1;
const LINE_JOIN_ROUND: i32 = 1;
const UTF8: u32 = 0x0800_0100;

/// A Core Foundation object, released when dropped.
struct Owned(Ref);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn srgb() -> Owned {
    Owned(unsafe { CGColorSpaceCreateWithName(kCGColorSpaceSRGB) })
}

fn color(rgb: u32, alpha: CGFloat) -> Owned {
    let channel = |shift: u32| ((rgb >> shift) & 255) as CGFloat / 255.0;
    Owned(unsafe { CGColorCreateSRGB(channel(16), channel(8), channel(0), alpha) })
}

/// A rectangle with continuous ("squircle") corners, the shape of macOS app icons.
fn squircle(r: CGRect, k: CGFloat) -> Owned {
    let (x, y, w, h) = (r.origin.x, r.origin.y, r.size.width, r.size.height);
    let p = unsafe { CGPathCreateMutable() };
    unsafe { CGPathMoveToPoint(p, ptr::null(), x + 1.52866483 * k, y) };
    // From the end of one edge to the start of the next, around the corner (cx, cy). (dx1, dy1)
    // points back along the incoming edge, (dx2, dy2) along the outgoing one.
    let corner = |cx: CGFloat, cy: CGFloat, dx1: CGFloat, dy1: CGFloat, dx2: CGFloat, dy2: CGFloat| {
        let pt = |a: CGFloat, b: CGFloat| CGPoint { x: cx + dx1 * a * k + dx2 * b * k, y: cy + dy1 * a * k + dy2 * b * k };
        let curve = |to: CGPoint, c1: CGPoint, c2: CGPoint| unsafe {
            CGPathAddCurveToPoint(p, ptr::null(), c1.x, c1.y, c2.x, c2.y, to.x, to.y);
        };
        let start = pt(1.52866483, 0.0);
        unsafe { CGPathAddLineToPoint(p, ptr::null(), start.x, start.y) };
        curve(pt(0.63149399, 0.07491100), pt(1.08849296, 0.0), pt(0.86840694, 0.0));
        curve(pt(0.07491100, 0.63149399), pt(0.37282383, 0.16906599), pt(0.16906599, 0.37282383));
        curve(pt(0.0, 1.52866483), pt(0.0, 0.86840694), pt(0.0, 1.08849296));
    };
    corner(x + w, y, -1.0, 0.0, 0.0, 1.0); // bottom right (y grows upward)
    corner(x + w, y + h, 0.0, -1.0, -1.0, 0.0); // top right
    corner(x, y + h, 1.0, 0.0, 0.0, -1.0); // top left
    corner(x, y, 0.0, 1.0, 1.0, 0.0); // bottom left
    unsafe { CGPathCloseSubpath(p) };
    Owned(p)
}

fn fill(g: Ref, path: &Owned, rgb: u32, alpha: CGFloat) {
    let color = color(rgb, alpha);
    unsafe {
        CGContextAddPath(g, path.0);
        CGContextSetFillColorWithColor(g, color.0);
        CGContextFillPath(g);
    }
}

fn gradient_fill(g: Ref, path: &Owned, top: u32, bottom: u32, y0: CGFloat, y1: CGFloat) {
    let (top, bottom) = (color(top, 1.0), color(bottom, 1.0));
    let colors = [top.0, bottom.0];
    unsafe {
        let array = Owned(CFArrayCreate(ptr::null_mut(), colors.as_ptr(), 2, &kCFTypeArrayCallBacks));
        let gradient = Owned(CGGradientCreateWithColors(srgb().0, array.0, ptr::null()));
        CGContextSaveGState(g);
        CGContextAddPath(g, path.0);
        CGContextClip(g);
        CGContextDrawLinearGradient(g, gradient.0, CGPoint { x: 0.0, y: y1 }, CGPoint { x: 0.0, y: y0 }, 0);
        CGContextRestoreGState(g);
    }
}

fn shadow(g: Ref, dy: CGFloat, blur: CGFloat, rgb: u32, alpha: CGFloat) {
    let color = color(rgb, alpha);
    unsafe { CGContextSetShadowWithColor(g, CGSize { width: 0.0, height: dy }, blur, color.0) };
}

/// The icon at one size, as PNG.
fn render(pixels: usize) -> Vec<u8> {
    let space = srgb();
    let g = Owned(unsafe {
        CGBitmapContextCreate(ptr::null_mut(), pixels, pixels, 8, 0, space.0, IMAGE_ALPHA_PREMULTIPLIED_LAST)
    });
    let g = g.0;
    unsafe { CGContextScaleCTM(g, pixels as CGFloat / 1024.0, pixels as CGFloat / 1024.0) };

    // The tile: the macOS icon grid's 824-point square, with a soft shadow below it.
    let tile = squircle(rect(100.0, 100.0, 824.0, 824.0), 120.0);
    unsafe { CGContextSaveGState(g) };
    shadow(g, -12.0, 30.0, 0x000000, 0.32);
    fill(g, &tile, 0x1C1C1E, 1.0);
    unsafe { CGContextRestoreGState(g) };
    gradient_fill(g, &tile, 0x4A4A4F, 0x1D1D20, 100.0, 924.0);

    // Nine app tiles, quiet greys, brighter towards the top as if lit from above.
    let (size, gap): (CGFloat, CGFloat) = (168.0, 46.0);
    let origin = 512.0 - (3.0 * size + 2.0 * gap) / 2.0;
    for row in 0..3u32 {
        for column in 0..3u32 {
            if row == 1 && column == 1 {
                continue;
            }
            let x = origin + column as CGFloat * (size + gap);
            let y = origin + row as CGFloat * (size + gap);
            let small = squircle(rect(x, y, size, size), 25.0);
            let lift = row * 0x08 * 0x010101;
            gradient_fill(g, &small, 0x6A6A70 + lift, 0x4E4E54 + lift, y, y + size);
        }
    }

    // The middle tile, launching: larger, raised, blue, with an arrow pointing up.
    let big: CGFloat = 236.0;
    let (bx, by) = (512.0 - big / 2.0, 512.0 - big / 2.0 + 14.0);
    let launched = squircle(rect(bx, by, big, big), 35.0);
    unsafe { CGContextSaveGState(g) };
    shadow(g, -18.0, 40.0, 0x000000, 0.5);
    fill(g, &launched, 0x1F6FEB, 1.0);
    unsafe { CGContextRestoreGState(g) };
    gradient_fill(g, &launched, 0x5AC8FA, 0x1A5FE0, by, by + big);

    let (cx, top, bottom, wing) = (512.0, by + big * 0.76, by + big * 0.24, big * 0.2);
    let white = color(0xFFFFFF, 1.0);
    unsafe {
        let arrow = Owned(CGPathCreateMutable());
        CGPathMoveToPoint(arrow.0, ptr::null(), cx, bottom);
        CGPathAddLineToPoint(arrow.0, ptr::null(), cx, top);
        CGPathMoveToPoint(arrow.0, ptr::null(), cx - wing, top - wing);
        CGPathAddLineToPoint(arrow.0, ptr::null(), cx, top);
        CGPathAddLineToPoint(arrow.0, ptr::null(), cx + wing, top - wing);
        CGContextAddPath(g, arrow.0);
        CGContextSetStrokeColorWithColor(g, white.0);
        CGContextSetLineWidth(g, big * 0.105);
        CGContextSetLineCap(g, LINE_CAP_ROUND);
        CGContextSetLineJoin(g, LINE_JOIN_ROUND);
        CGContextStrokePath(g);
    }

    unsafe {
        let image = Owned(CGBitmapContextCreateImage(g));
        let data = Owned(CFDataCreateMutable(ptr::null_mut(), 0));
        let png = CString::new("public.png").unwrap();
        let kind = Owned(CFStringCreateWithCString(ptr::null_mut(), png.as_ptr(), UTF8));
        let destination = Owned(CGImageDestinationCreateWithData(data.0, kind.0, 1, ptr::null_mut()));
        CGImageDestinationAddImage(destination.0, image.0, ptr::null_mut());
        if !CGImageDestinationFinalize(destination.0) {
            eprintln!("icon: couldn't encode the picture");
            std::process::exit(1);
        }
        std::slice::from_raw_parts(CFDataGetBytePtr(data.0), CFDataGetLength(data.0) as usize).to_vec()
    }
}

/// The .icns container, written directly: iconutil re-encodes the pictures about twice as large.
fn icns(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (kind, png) in entries {
        body.extend_from_slice(kind.as_bytes());
        body.extend_from_slice(&(png.len() as u32 + 8).to_be_bytes());
        body.extend_from_slice(png);
    }
    let mut file = b"icns".to_vec();
    file.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
    file.extend_from_slice(&body);
    file
}

fn write(path: &str, bytes: &[u8]) {
    if let Err(error) = std::fs::write(path, bytes) {
        eprintln!("icon: couldn't write {path}: {error}");
        std::process::exit(1);
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    if arguments.len() < 2 {
        eprintln!("usage: icon <out.icns> [preview.png]");
        std::process::exit(1);
    }
    // Sizes above 256pt@2x are left out on purpose: Finder scales up, and the app stays small.
    let sizes = [("icp4", 16), ("ic11", 32), ("icp5", 32), ("ic12", 64), ("ic07", 128), ("ic13", 256), ("ic08", 256), ("ic14", 512)];
    let entries: Vec<(&str, Vec<u8>)> = sizes.iter().map(|&(kind, pixels)| (kind, render(pixels))).collect();
    write(&arguments[1], &icns(&entries));
    if arguments.len() > 2 {
        write(&arguments[2], &render(512));
    }
}
