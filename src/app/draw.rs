//! Drawing shared by every view: CPU rendering into IOSurfaces, text lines, colours, and the few
//! glyphs (drawn with paths: system symbol images would load the whole symbol catalog for seven
//! glyphs).

use alloc::boxed::Box;
use alloc::string::String;
use core::cell::OnceCell;
use core::ffi::{CStr, c_void};
use core::ptr;

use pounce::os::{ceil, round};

use crate::MainThread;
use crate::sys::appkit::*;
use crate::sys::cg::*;
use crate::sys::frameworks::*;
use crate::sys::objc::*;

struct Shared {
    srgb: *mut CGColorSpace,
    white: Obj,
    black: Obj,
}

static SHARED: MainThread<OnceCell<Shared>> = MainThread(OnceCell::new());

fn shared() -> &'static Shared {
    SHARED.0.get_or_init(|| unsafe {
        let srgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB); // kept for good
        let color = |v: f64| -> Obj {
            let c: Id = msg![cls!(NSColor), colorWithSRGBRed: v, green: v, blue: v, alpha: 1.0f64];
            Obj::from_borrowed(c).unwrap_or_else(|| pounce::os::abort())
        };
        Shared { srgb, white: color(1.0), black: color(0.0) }
    })
}

pub fn srgb() -> *mut CGColorSpace {
    shared().srgb
}

// White and black in sRGB, like the system colours: NSColor.whiteColor and blackColor are gray-space
// colours, and drawing one into an sRGB surface goes through a ColorSync conversion that leaves a
// lookup table behind.
pub fn white() -> Id {
    shared().white.id()
}

pub fn black() -> Id {
    shared().black.id()
}

/// An 8-bit BGRA IOSurface drawn on the CPU, tagged with the colour space it was drawn in. Used as
/// a layer's contents, the window server composites straight from this memory, so the pixels
/// exist only once (a CGImage would be copied for it), and it matches colours to the display
/// itself, outside Pounce.
pub fn make_surface(
    width: usize,
    height: usize,
    space: *mut CGColorSpace,
    draw: impl FnOnce(*mut CGContext),
) -> Option<CFRef<c_void>> {
    if width == 0 || height == 0 {
        return None;
    }
    unsafe {
        let numbers = [
            cf_number_i64(width as i64),
            cf_number_i64(height as i64),
            cf_number_i64(4),
            cf_number_i64(0x4247_5241), // 'BGRA'
        ];
        let properties = cf_dictionary(&[
            (kIOSurfaceWidth.cast(), numbers[0].cast_const()),
            (kIOSurfaceHeight.cast(), numbers[1].cast_const()),
            (kIOSurfaceBytesPerElement.cast(), numbers[2].cast_const()),
            (kIOSurfacePixelFormat.cast(), numbers[3].cast_const()),
        ]);
        let surface = CFRef::adopt(IOSurfaceCreate(properties));
        CFRelease(properties);
        for n in numbers {
            CFRelease(n);
        }
        if surface.is_null() {
            return None;
        }
        let description = CGColorSpaceCopyPropertyList(space);
        if !description.is_null() {
            IOSurfaceSetValue(surface.get(), kIOSurfaceColorSpace, description);
            CFRelease(description);
        }
        IOSurfaceLock(surface.get(), 0, ptr::null_mut());
        let context = CGBitmapContextCreate(
            IOSurfaceGetBaseAddress(surface.get()),
            width,
            height,
            8,
            IOSurfaceGetBytesPerRow(surface.get()),
            space,
            BITMAP_PREMULTIPLIED_FIRST_32_LITTLE,
        );
        if context.is_null() {
            IOSurfaceUnlock(surface.get(), 0, ptr::null_mut());
            return None;
        }
        draw(context);
        CFRelease(context.cast());
        IOSurfaceUnlock(surface.get(), 0, ptr::null_mut());
        Some(surface)
    }
}

/// Renders a view's drawing on the CPU into its layer's contents. The system's own drawing path
/// moves larger views onto the GPU, which loads a couple of megabytes of shaders for good.
pub fn render_into_layer(view: Id, draw: impl FnOnce(CGRect)) {
    unsafe {
        let bounds: CGRect = msg![view, bounds];
        let size = bounds.size;
        let window: Id = msg![view, window];
        let scale: f64 = if window.is_null() { 2.0 } else { msg![window, backingScaleFactor] };
        let width = ceil(size.width * scale) as usize;
        let height = ceil(size.height * scale) as usize;
        let surface = make_surface(width, height, srgb(), |context| {
            CGContextScaleCTM(context, scale, scale);
            CGContextTranslateCTM(context, 0.0, size.height);
            CGContextScaleCTM(context, 1.0, -1.0);
            call![cls!(NSGraphicsContext), saveGraphicsState];
            let graphics: Id = msg![cls!(NSGraphicsContext), graphicsContextWithCGContext: context, flipped: true];
            call![cls!(NSGraphicsContext), setCurrentContext: graphics];
            draw(bounds);
            call![cls!(NSGraphicsContext), restoreGraphicsState];
        });
        let layer: Id = msg![view, layer];
        if layer.is_null() {
            return;
        }
        call![layer, setContentsScale: scale];
        let contents: Id = surface.as_ref().map_or(NIL, |s| s.get().cast());
        call![layer, setContents: contents];
    }
}

/// The current graphics context's Core Graphics context, while a view draws.
pub fn current_context() -> *mut CGContext {
    unsafe {
        let graphics: Id = msg![cls!(NSGraphicsContext), currentContext];
        if graphics.is_null() { ptr::null_mut() } else { msg![graphics, CGContext] }
    }
}

/// A colour resolved for a view's appearance (light or dark), for Core Graphics and Core
/// Animation. The result is retained.
pub fn resolved(view: Id, color: Id) -> CFRef<c_void> {
    unsafe extern "C" fn resolve(block: *const Block<(Id, *mut *const c_void)>) {
        let (color, out) = unsafe { Block::captured(block) };
        unsafe { *out = msg![color, CGColor] };
    }
    let mut cg: *const c_void = ptr::null();
    unsafe {
        let appearance: Id = msg![view, effectiveAppearance];
        let block = Block::on_stack(resolve as *const c_void, (color, &raw mut cg));
        call![appearance, performAsCurrentDrawingAppearance: block.as_id()];
        if cg.is_null() {
            cg = msg![color, CGColor];
        }
        CFRef::adopt(CFRetain(cg).cast_mut())
    }
}

// Colours and fonts.

pub fn label_color() -> Id {
    unsafe { msg![cls!(NSColor), labelColor] }
}

pub fn secondary_label_color() -> Id {
    unsafe { msg![cls!(NSColor), secondaryLabelColor] }
}

pub fn tertiary_label_color() -> Id {
    unsafe { msg![cls!(NSColor), tertiaryLabelColor] }
}

pub fn separator_color() -> Id {
    unsafe { msg![cls!(NSColor), separatorColor] }
}

pub fn accent_color() -> Id {
    unsafe { msg![cls!(NSColor), controlAccentColor] }
}

pub fn with_alpha(color: Id, alpha: f64) -> Id {
    unsafe { msg![color, colorWithAlphaComponent: alpha] }
}

pub fn system_font(size: f64, weight: f64) -> Id {
    unsafe { msg![cls!(NSFont), systemFontOfSize: size, weight: weight] }
}

pub fn weight_regular() -> f64 {
    unsafe { NSFontWeightRegular }
}

pub fn weight_medium() -> f64 {
    unsafe { NSFontWeightMedium }
}

pub fn weight_semibold() -> f64 {
    unsafe { NSFontWeightSemibold }
}

pub fn set_fill(color: Id) {
    unsafe { call![color, setFill] }
}

pub fn set_stroke(color: Id) {
    unsafe { call![color, setStroke] }
}

/// Fills a rectangle, composited over what is already there.
pub fn fill_rect(r: CGRect) {
    unsafe { NSRectFillUsingOperation(r, NS_COMPOSITING_OPERATION_SOURCE_OVER) }
}

pub const NS_COMPOSITING_OPERATION_SOURCE_OVER: usize = 2;

pub fn rounded_path(r: CGRect, radius: f64) -> Id {
    unsafe { msg![cls!(NSBezierPath), bezierPathWithRoundedRect: r, xRadius: radius, yRadius: radius] }
}

pub fn fill_rounded(r: CGRect, radius: f64) {
    unsafe { call![rounded_path(r, radius), fill] }
}

pub fn fill_oval(r: CGRect) {
    unsafe {
        let path: Id = msg![cls!(NSBezierPath), bezierPathWithOvalInRect: r];
        call![path, fill];
    }
}

// Text drawn with AppKit's string drawing.

/// A new NSString.
pub fn ns(s: &str) -> Obj {
    ns_string(s)
}

/// Text attributes: a font and a colour.
pub fn attributes(font: Id, color: Id) -> Obj {
    unsafe {
        let objects = [font, color];
        let keys = [NSFontAttributeName, NSForegroundColorAttributeName];
        let alloc: Id = msg![cls!(NSDictionary), alloc];
        let dict: Id = msg![alloc, initWithObjects: objects.as_ptr(), forKeys: keys.as_ptr(), count: 2usize];
        Obj::from_owned(dict).unwrap_or_else(|| pounce::os::abort())
    }
}

/// The system font at `size` and `weight` in `color`.
pub fn text_style(size: f64, weight: f64, color: Id) -> Obj {
    attributes(system_font(size, weight), color)
}

pub fn text_size(text: Id, attributes: Id) -> CGSize {
    unsafe { msg![text, sizeWithAttributes: attributes] }
}

pub fn draw_at(text: Id, at: CGPoint, attributes: Id) {
    unsafe { call![text, drawAtPoint: at, withAttributes: attributes] }
}

/// Draws one line of text whose middle sits at `mid_y`.
pub fn draw_text(text: Id, x: f64, mid_y: f64, attributes: Id) {
    let size = text_size(text, attributes);
    draw_at(text, point(x, round(mid_y - size.height / 2.0)), attributes);
}

// Text drawn with Core Text.

/// A line whose colour comes from the context, so one line serves selected and unselected rows.
pub fn make_line(text: &str, font: Id) -> CFRef<c_void> {
    let string = ns(text);
    make_line_ns(string.id(), font)
}

pub fn make_line_ns(string: Id, font: Id) -> CFRef<c_void> {
    unsafe {
        let attributed = context_colored(string, font);
        CFRef::adopt(CTLineCreateWithAttributedString(attributed.id()))
    }
}

/// An attributed string in `font` whose colour comes from the drawing context.
pub fn context_colored(string: Id, font: Id) -> Obj {
    unsafe {
        let objects: [Id; 2] = [font, kCFBooleanTrue as Id];
        let keys: [Id; 2] = [NSFontAttributeName, kCTForegroundColorFromContextAttributeName as Id];
        let dict: Id = msg![cls!(NSDictionary), dictionaryWithObjects: objects.as_ptr(), forKeys: keys.as_ptr(), count: 2usize];
        let alloc: Id = msg![cls!(NSMutableAttributedString), alloc];
        let text: Id = msg![alloc, initWithString: string, attributes: dict];
        Obj::from_owned(text).unwrap_or_else(|| pounce::os::abort())
    }
}

pub fn line_width(line: *mut c_void) -> f64 {
    if line.is_null() {
        return 0.0;
    }
    unsafe { CTLineGetTypographicBounds(line, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) }
}

/// Draws a line vertically centred in a band `height` tall starting at `top` (flipped view).
pub fn draw_line(context: *mut CGContext, line: *mut c_void, x: f64, top: f64, height: f64, font: Id, color: *const c_void) {
    unsafe {
        let ascender: f64 = msg![font, ascender];
        let descender: f64 = msg![font, descender];
        let baseline = round(top + (height - ascender + descender) / 2.0 + ascender);
        CGContextSaveGState(context);
        CGContextSetTextMatrix(context, CGAffineTransform { d: -1.0, ..IDENTITY }); // the view is flipped
        CGContextSetTextPosition(context, x, baseline);
        CGContextSetFillColorWithColor(context, color);
        CTLineDraw(line, context);
        CGContextRestoreGState(context);
    }
}

// Text drawn with AppKit, in the system font.

/// Draws one line of text whose middle sits at `mid_y`.
pub fn draw_label(text: &str, x: f64, mid_y: f64, size: f64, weight: f64, color: Id) {
    let text = ns(text);
    let style = text_style(size, weight, color);
    draw_text(text.id(), x, mid_y, style.id());
}

/// The width of a line of text, rounded up to whole points.
pub fn text_width(text: &str, size: f64, weight: f64) -> f64 {
    let text = ns(text);
    let style = text_style(size, weight, label_color());
    ceil(text_size(text.id(), style.id()).width)
}

/// A line with some characters (indices into its Unicode scalars) in a bolder font, cut to
/// `width` with an ellipsis.
pub fn make_emphasized_line(text: &str, font: Id, bold: Id, emphasized: &[usize], width: f64) -> CFRef<c_void> {
    let string = ns(text);
    let attributed = context_colored(string.id(), font);
    if !emphasized.is_empty() {
        // Scalar indices to UTF-16 ranges.
        let mut offsets = alloc::vec::Vec::with_capacity(text.len() + 1);
        let mut offset = 0usize;
        for c in text.chars() {
            offsets.push(offset);
            offset += c.len_utf16();
        }
        offsets.push(offset);
        for &i in emphasized {
            if i + 1 < offsets.len() {
                let range = NSRange { location: offsets[i], length: offsets[i + 1] - offsets[i] };
                unsafe { call![attributed, addAttribute: NSFontAttributeName, value: bold, range: range] };
            }
        }
    }
    let line = unsafe { CFRef::adopt(CTLineCreateWithAttributedString(attributed.id())) };
    if line_width(line.get()) <= width {
        return line;
    }
    let ellipsis = make_line("…", font);
    let cut = unsafe { CTLineCreateTruncatedLine(line.get(), width, CT_LINE_TRUNCATION_END, ellipsis.get()) };
    if cut.is_null() { line } else { unsafe { CFRef::adopt(cut) } }
}

// Glyphs.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Search,
    Equals,
    Check,
    Power,
    Plus,
    Minus,
    Note,
}

fn stroked(width: f64) -> Id {
    unsafe {
        let path: Id = msg![cls!(NSBezierPath), bezierPath];
        call![path, setLineWidth: width];
        call![path, setLineCapStyle: NS_LINE_CAP_STYLE_ROUND];
        call![path, setLineJoinStyle: NS_LINE_JOIN_STYLE_ROUND];
        path
    }
}

fn move_to(path: Id, p: CGPoint) {
    unsafe { call![path, moveToPoint: p] }
}

fn line_to(path: Id, p: CGPoint) {
    unsafe { call![path, lineToPoint: p] }
}

/// Draws one of Pounce's glyphs into a square of a flipped view.
pub fn draw_glyph(glyph: Glyph, frame: CGRect, color: Id) {
    let s = frame.size.width.min(frame.size.height);
    let x0 = frame.min_x() + (frame.size.width - s) / 2.0;
    let y0 = frame.min_y() + (frame.size.height - s) / 2.0;
    let p = |x: f64, y: f64| point(x0 + x * s, y0 + y * s);
    let path = stroked((s * 0.1).max(1.5));
    set_stroke(color);

    unsafe {
        match glyph {
            Glyph::Search => {
                call![path, appendBezierPathWithOvalInRect: rect(x0 + 0.1 * s, y0 + 0.1 * s, 0.6 * s, 0.6 * s)];
                move_to(path, p(0.64, 0.64));
                line_to(path, p(0.9, 0.9));
            }
            Glyph::Equals => {
                move_to(path, p(0.2, 0.38));
                line_to(path, p(0.8, 0.38));
                move_to(path, p(0.2, 0.62));
                line_to(path, p(0.8, 0.62));
            }
            Glyph::Check => {
                move_to(path, p(0.22, 0.52));
                line_to(path, p(0.42, 0.72));
                line_to(path, p(0.78, 0.3));
            }
            Glyph::Plus => {
                move_to(path, p(0.5, 0.18));
                line_to(path, p(0.5, 0.82));
                move_to(path, p(0.18, 0.5));
                line_to(path, p(0.82, 0.5));
            }
            Glyph::Minus => {
                move_to(path, p(0.18, 0.5));
                line_to(path, p(0.82, 0.5));
            }
            Glyph::Power => {
                // An open ring with a bar through the gap (the views are flipped: angles run
                // clockwise).
                call![
                    path,
                    appendBezierPathWithArcWithCenter: p(0.5, 0.54),
                    radius: 0.34 * s,
                    startAngle: -58.0f64,
                    endAngle: 238.0f64,
                    clockwise: false
                ];
                move_to(path, p(0.5, 0.1));
                line_to(path, p(0.5, 0.5));
            }
            Glyph::Note => {
                // A page with three lines of writing, the last one short.
                call![path, setLineWidth: (s * 0.08).max(1.2)];
                let page = rect(x0 + 0.17 * s, y0 + 0.08 * s, 0.66 * s, 0.84 * s);
                call![path, appendBezierPathWithRoundedRect: page, xRadius: 0.12 * s, yRadius: 0.12 * s];
                for (y, end) in [(0.32, 0.67), (0.5, 0.67), (0.68, 0.52)] {
                    move_to(path, p(0.33, y));
                    line_to(path, p(end, y));
                }
            }
        }
        call![path, stroke];
    }
}

// Views whose Rust state hangs off an instance variable.

/// A class made here for a view, with the offset of the instance variable that holds its state.
pub struct ViewClass {
    pub class: Id,
    pub superclass: Id,
    pub state: isize,
}

/// A view kind whose state lives in Rust.
pub trait ViewState: Sized + 'static {
    fn class() -> &'static ViewClass;
}

/// Starts a class for a view kind `T`, with its state variable and the method that frees it.
pub fn view_class<T: ViewState>(name: &CStr, superclass: Id) -> ClassDecl {
    let mut d = ClassDecl::new(name, superclass);
    d.ivar::<*mut c_void>(c"state", c"^v");
    unsafe { d.method(sel!("dealloc"), dealloc_state::<T> as *const c_void, c"v@:") };
    d
}

/// Starts a canvas class: a flipped, layer-backed view whose `drawRect:` runs on the CPU into its
/// layer's contents.
pub fn canvas_class<T: ViewState>(name: &CStr) -> ClassDecl {
    let mut d = view_class::<T>(name, cls!(NSView));
    unsafe {
        d.method(sel!("isFlipped"), return_yes as *const c_void, c"B@:");
        d.method(sel!("wantsUpdateLayer"), return_yes as *const c_void, c"B@:");
        d.method(sel!("updateLayer"), canvas_update_layer as *const c_void, c"v@:");
        d.method(sel!("viewDidChangeEffectiveAppearance"), appearance_changed as *const c_void, c"v@:");
    }
    d
}

// Light or dark mode switched while the window is open.
unsafe extern "C" fn appearance_changed(view: Id, _: Sel) {
    call_super!(view, cls!(NSView), viewDidChangeEffectiveAppearance);
    set_needs_display(view);
}

pub fn register_view(d: ClassDecl, superclass: Id) -> ViewClass {
    let class = d.register();
    ViewClass { class, superclass, state: ivar_offset(class, c"state") }
}

pub unsafe extern "C" fn return_yes(_: Id, _: Sel) -> bool {
    true
}

pub unsafe extern "C" fn return_no(_: Id, _: Sel) -> bool {
    false
}

unsafe extern "C" fn canvas_update_layer(view: Id, _: Sel) {
    render_into_layer(view, |bounds| unsafe { call![view, drawRect: bounds] });
}

unsafe extern "C" fn dealloc_state<T: ViewState>(view: Id, _: Sel) {
    let class = T::class();
    unsafe {
        let slot = view.cast::<u8>().offset(class.state).cast::<*mut T>();
        let state = *slot;
        *slot = ptr::null_mut();
        if !state.is_null() {
            drop(Box::from_raw(state));
        }
    }
    call_super!(view, class.superclass, dealloc);
}

/// A new view of kind `T` (+1) holding `state`.
pub fn new_view<T: ViewState>(frame: CGRect, state: T) -> Obj {
    let class = T::class();
    unsafe {
        let view: Id = msg![class.class, alloc];
        let view: Id = msg![view, initWithFrame: frame];
        let view = Obj::from_owned(view).unwrap_or_else(|| pounce::os::abort());
        *view.id().cast::<u8>().offset(class.state).cast::<*mut T>() = Box::into_raw(Box::new(state));
        view
    }
}

/// A new canvas view of kind `T`: layer-backed, redrawn when marked as needing display.
pub fn new_canvas<T: ViewState>(frame: CGRect, state: T) -> Obj {
    let view = new_view(frame, state);
    unsafe {
        call![view, setWantsLayer: true];
        call![view, setLayerContentsRedrawPolicy: NS_VIEW_LAYER_CONTENTS_REDRAW_ON_SET_NEEDS_DISPLAY];
    }
    view
}

/// The state of a view of kind `T`, if it has one yet.
pub fn try_state<T: ViewState>(view: Id) -> Option<&'static T> {
    if view.is_null() {
        return None;
    }
    let kind: bool = unsafe { msg![view, isKindOfClass: T::class().class] };
    if !kind {
        return None; // another kind of view: it has no such state
    }
    unsafe { (*view.cast::<u8>().offset(T::class().state).cast::<*mut T>()).as_ref() }
}

/// The state of a view of kind `T`.
pub fn state<T: ViewState>(view: Id) -> &'static T {
    if view.is_null() {
        unsafe { pounce::os::abort() };
    }
    unsafe { (*view.cast::<u8>().offset(T::class().state).cast::<*mut T>()).as_ref() }.unwrap_or_else(|| unsafe { pounce::os::abort() })
}

pub fn set_needs_display(view: Id) {
    unsafe { call![view, setNeedsDisplay: true] }
}

pub fn bounds(view: Id) -> CGRect {
    unsafe { msg![view, bounds] }
}

pub fn set_frame(view: Id, frame: CGRect) {
    if !view.is_null() {
        unsafe { call![view, setFrame: frame] }
    }
}

pub fn set_hidden(view: Id, hidden: bool) {
    if !view.is_null() {
        unsafe { call![view, setHidden: hidden] }
    }
}

/// Where an event happened, in a view's coordinates.
pub fn location(view: Id, event: Id) -> CGPoint {
    unsafe {
        let p: CGPoint = msg![event, locationInWindow];
        msg![view, convertPoint: p, fromView: NIL]
    }
}

pub fn add_tracking_area(view: Id, options: usize) {
    unsafe {
        let area: Id = msg![cls!(NSTrackingArea), alloc];
        let area: Id = msg![area, initWithRect: ZERO_RECT, options: options, owner: view, userInfo: NIL];
        call![view, addTrackingArea: area];
        drop(Obj::from_owned(area));
    }
}

/// A Rust string from UTF-16 code units (unpaired surrogates become U+FFFD).
pub fn from_utf16(units: &[u16]) -> String {
    char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or('\u{FFFD}')).collect()
}
