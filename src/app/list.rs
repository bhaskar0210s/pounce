//! The rows under the search line: apps, notes and pages of System Settings (with the typed letters
//! in bold) and the calculator's answer. In Settings the same list shows a check mark on each one
//! that Pounce looks through. Drawn on the CPU, scrolled by Pounce.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, OnceCell, RefCell};
use core::ffi::c_void;

use pounce::os::{floor, round};

use crate::draw::*;
use crate::sys::appkit::*;
use crate::sys::cg::*;
use crate::sys::frameworks::*;
use crate::sys::objc::*;
use crate::{MainThread, app};

#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    App(String),       // path
    Note(String),      // Notes' identifier for it
    Pane(String),      // the System Settings extension that shows the page
    Calc(f64, String), // the value, and how it's shown
}

pub struct ResultRow {
    pub kind: Kind,
    pub name: String,
    pub bold: Vec<usize>,
    pub checked: Option<bool>,           // Settings: whether the app, note or page is added
    pub accessory: Option<&'static str>, // Settings: a button in the row ("Choose Notes")
    pub indented: bool,                  // Settings: a note under Notes, a page under System Settings
    pub detail: Option<&'static str>,    // grey, at the right: the app a note or page opens in
    pub icon_file: Option<String>,       // a note or page: the file whose icon it shows
    line: Option<CFRef<c_void>>,         // built on first draw
}

impl ResultRow {
    pub fn new(kind: Kind, name: String) -> ResultRow {
        ResultRow {
            kind,
            name,
            bold: Vec::new(),
            checked: None,
            accessory: None,
            indented: false,
            detail: None,
            icon_file: None,
            line: None,
        }
    }

    pub fn path(&self) -> Option<&str> {
        match &self.kind {
            Kind::App(path) => Some(path),
            _ => None,
        }
    }
}

/// Where a click landed in a row: on the row itself, on its circle (Settings) or on its button
/// (Settings).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Row,
    Check,
    Accessory,
}

pub const GUTTER: f64 = 6.0; // between the window's edge and a row's highlight
const INSET: f64 = 10.0; // between a highlight's edge and its contents
const NOTE_INDENT: f64 = 30.0; // a note under Notes, a page under System Settings
const ACCESSORY_SIZE: f64 = 12.0;

pub struct ResultList {
    row_height: Cell<f64>,
    icon_size: Cell<f64>,
    font_size: Cell<f64>,
    empty_text: RefCell<String>,
    accessibility_name: Cell<&'static str>,
    rows: RefCell<Vec<ResultRow>>,
    offset: Cell<f64>,
    pressed: Cell<isize>,
    elements: RefCell<Option<Vec<Obj>>>, // the rows for VoiceOver, made when it first asks
    /// The row under the pointer, lightly highlighted. It is not the selection: only the keyboard
    /// and clicks move that, so a nudge of the mouse never changes what Return opens or what
    /// Remove removes.
    hovered: Cell<isize>,
    selected: Cell<isize>,
}

static CLASS: MainThread<OnceCell<ViewClass>> = MainThread(OnceCell::new());

impl ViewState for ResultList {
    fn class() -> &'static ViewClass {
        CLASS.0.get_or_init(|| unsafe {
            let mut d = canvas_class::<ResultList>(c"PNResultList");
            d.method(sel!("acceptsFirstMouse:"), return_yes as *const c_void, c"B@:@");
            d.method(sel!("drawRect:"), draw as *const c_void, c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}");
            d.method(sel!("mouseMoved:"), mouse_moved as *const c_void, c"v@:@");
            d.method(sel!("mouseDragged:"), mouse_moved as *const c_void, c"v@:@");
            d.method(sel!("mouseExited:"), mouse_exited as *const c_void, c"v@:@");
            d.method(sel!("mouseDown:"), mouse_down as *const c_void, c"v@:@");
            d.method(sel!("mouseUp:"), mouse_up as *const c_void, c"v@:@");
            d.method(sel!("scrollWheel:"), scroll_wheel as *const c_void, c"v@:@");
            d.method(sel!("isAccessibilityElement"), return_yes as *const c_void, c"B@:");
            d.method(sel!("accessibilityRole"), accessibility_role as *const c_void, c"@@:");
            d.method(sel!("accessibilityLabel"), accessibility_label as *const c_void, c"@@:");
            d.method(sel!("accessibilityChildren"), accessibility_children as *const c_void, c"@@:");
            d.method(sel!("accessibilitySelectedChildren"), accessibility_selected as *const c_void, c"@@:");
            register_view(d, cls!(NSView))
        })
    }
}

/// A new list (+1).
pub fn new() -> Obj {
    let state = ResultList {
        row_height: Cell::new(44.0),
        icon_size: Cell::new(28.0),
        font_size: Cell::new(15.0),
        empty_text: RefCell::new(String::new()),
        accessibility_name: Cell::new("Results"),
        rows: RefCell::new(Vec::new()),
        offset: Cell::new(0.0),
        pressed: Cell::new(-1),
        elements: RefCell::new(None),
        hovered: Cell::new(-1),
        selected: Cell::new(-1),
    };
    let list = new_canvas(ZERO_RECT, state);
    unsafe {
        let layer: Id = msg![list, layer];
        if !layer.is_null() {
            call![layer, setMasksToBounds: true];
        }
    }
    add_tracking_area(
        list.id(),
        NS_TRACKING_MOUSE_MOVED | NS_TRACKING_MOUSE_ENTERED_AND_EXITED | NS_TRACKING_ACTIVE_ALWAYS | NS_TRACKING_IN_VISIBLE_RECT,
    );
    list
}

fn list(view: Id) -> &'static ResultList {
    state::<ResultList>(view)
}

pub fn set_metrics(view: Id, row_height: f64, icon_size: f64, font_size: f64) {
    let list = list(view);
    list.row_height.set(row_height);
    list.icon_size.set(icon_size);
    list.font_size.set(font_size);
}

pub fn row_height(view: Id) -> f64 {
    list(view).row_height.get()
}

pub fn set_empty_text(view: Id, text: &str) {
    let list = list(view);
    let mut empty = list.empty_text.borrow_mut();
    empty.clear();
    empty.push_str(text);
}

pub fn empty_text(view: Id) -> String {
    list(view).empty_text.borrow().clone()
}

pub fn set_accessibility_name(view: Id, name: &'static str) {
    list(view).accessibility_name.set(name);
}

pub fn count(view: Id) -> usize {
    list(view).rows.borrow().len()
}

/// Reads the rows (borrowed for the call).
pub fn with_rows<R>(view: Id, read: impl FnOnce(&[ResultRow]) -> R) -> R {
    read(&list(view).rows.borrow())
}

pub fn selected(view: Id) -> isize {
    list(view).selected.get()
}

pub fn content_height(view: Id) -> f64 {
    let list = list(view);
    let count = list.rows.borrow().len();
    if count == 0 { 0.0 } else { count as f64 * list.row_height.get() + 2.0 * GUTTER }
}

fn set_hovered(view: Id, row: isize) {
    let list = list(view);
    if list.hovered.replace(row) != row {
        set_needs_display(view);
    }
}

pub fn set_selected(view: Id, row: isize) {
    let list = list(view);
    if list.selected.replace(row) == row {
        return;
    }
    set_needs_display(view);
    selection_changed_for_accessibility(view, list);
    app().popup.update_footer();
}

/// New rows, with the first one selected (`select`) or none until an arrow key or the pointer
/// picks one.
pub fn set_rows(view: Id, rows: Vec<ResultRow>, select: bool) {
    let list = list(view);
    let empty = rows.is_empty();
    *list.rows.borrow_mut() = rows;
    *list.elements.borrow_mut() = None;
    list.offset.set(0.0);
    set_hovered(view, -1);
    set_selected(view, if empty || !select { -1 } else { 0 });
    set_needs_display(view);
}

pub fn set_checked(view: Id, checked: bool, index: usize) {
    let list = list(view);
    {
        let mut rows = list.rows.borrow_mut();
        let Some(row) = rows.get_mut(index) else { return };
        row.checked = Some(checked);
    }
    *list.elements.borrow_mut() = None;
    set_needs_display(view);
    app().popup.update_footer();
}

pub fn clear(view: Id) {
    let list = list(view);
    list.rows.borrow_mut().clear();
    *list.elements.borrow_mut() = None;
    list.selected.set(-1);
    list.hovered.set(-1);
    list.offset.set(0.0);
}

pub fn rect_of_row(view: Id, index: usize) -> CGRect {
    let list = list(view);
    let height = list.row_height.get();
    rect(GUTTER, GUTTER + index as f64 * height - list.offset.get(), bounds(view).size.width - 2.0 * GUTTER, height)
}

/// The circle at the right end of a Settings row.
fn check_rect(frame: CGRect) -> CGRect {
    rect(frame.max_x() - INSET - 20.0, round(frame.mid_y() - 10.0), 20.0, 20.0)
}

/// A row's button, left of its circle.
fn accessory_rect(title: &str, frame: CGRect, has_check: bool) -> CGRect {
    let width = text_width(title, ACCESSORY_SIZE, weight_medium()) + 20.0;
    let right = if has_check { check_rect(frame).min_x() - 12.0 } else { frame.max_x() - INSET };
    rect(right - width, round(frame.mid_y() - 11.0), width, 22.0)
}

fn row_at(view: Id, p: CGPoint) -> isize {
    let list = list(view);
    let b = bounds(view);
    if p.x < GUTTER || p.x > b.size.width - GUTTER || p.y < 0.0 || p.y > b.size.height {
        return -1;
    }
    let y = p.y + list.offset.get() - GUTTER;
    let index = floor(y / list.row_height.get());
    if y >= 0.0 && index < list.rows.borrow().len() as f64 { index as isize } else { -1 }
}

pub fn move_to(view: Id, index: isize) {
    let count = count(view) as isize;
    if count == 0 {
        return;
    }
    set_selected(view, index.clamp(0, count - 1));
    scroll_to_selection(view);
}

pub fn scroll_to_selection(view: Id) {
    let list = list(view);
    let selected = list.selected.get();
    if selected < 0 {
        return;
    }
    let height = list.row_height.get();
    let top = GUTTER + selected as f64 * height;
    let offset = list.offset.get();
    let visible = bounds(view).size.height;
    if top - GUTTER < offset {
        scroll(view, top - GUTTER);
    } else if top + height + GUTTER > offset + visible {
        scroll(view, top + height + GUTTER - visible);
    }
}

fn scroll(view: Id, target: f64) {
    let list = list(view);
    let target = target.min((content_height(view) - bounds(view).size.height).max(0.0)).max(0.0);
    if target == list.offset.get() {
        return;
    }
    list.offset.set(target);
    if let Some(elements) = list.elements.borrow().as_ref() {
        for (index, element) in elements.iter().enumerate() {
            unsafe { call![element, setAccessibilityFrameInParentSpace: rect_of_row(view, index)] };
        }
    }
    set_needs_display(view);
}

// Drawing

fn plain_font(size: f64) -> Id {
    unsafe { msg![cls!(NSFont), systemFontOfSize: size] }
}

unsafe extern "C" fn draw(view: Id, _: Sel, dirty: CGRect) {
    let context = current_context();
    if context.is_null() {
        return;
    }
    let list = list(view);
    let b = bounds(view);
    let width = b.size.width;
    if list.rows.borrow().is_empty() {
        let empty = list.empty_text.borrow();
        if !empty.is_empty() {
            let size = text_width(&empty, 13.0, weight_regular());
            draw_label(&empty, round((width - size) / 2.0), b.mid_y(), 13.0, weight_regular(), secondary_label_color());
        }
        return;
    }
    let window: Id = unsafe { msg![view, window] };
    let scale: f64 = if window.is_null() { 2.0 } else { unsafe { msg![window, backingScaleFactor] } };
    let label = resolved(view, label_color());
    let selected_text: *const c_void = unsafe { msg![white(), CGColor] };
    let secondary = resolved(view, secondary_label_color());
    let selected_secondary: *const c_void = unsafe { msg![with_alpha(white(), 0.8), CGColor] };
    let row_height = list.row_height.get();
    let icon_size = list.icon_size.get();
    let font = plain_font(list.font_size.get());
    let bold_font = system_font(list.font_size.get(), weight_semibold());
    let offset = list.offset.get();
    let count = list.rows.borrow().len() as isize;
    let first = (floor((dirty.min_y() + offset - GUTTER) / row_height) as isize).max(0);
    let last = (count - 1).min(floor((dirty.max_y() + offset - GUTTER) / row_height) as isize);
    if first > last {
        return;
    }
    let selected = list.selected.get();
    let hovered = list.hovered.get();

    for index in first..=last {
        let is_selected = index == selected;
        let frame = rect_of_row(view, index as usize);
        if is_selected {
            set_fill(accent_color());
            fill_rounded(frame, 8.0);
        } else if index == hovered {
            set_fill(with_alpha(label_color(), 0.07));
            fill_rounded(frame, 8.0);
        }
        let icon_box = rect(frame.min_x() + INSET, round(frame.mid_y() - icon_size / 2.0), icon_size, icon_size);
        let mut right = frame.max_x() - INSET;
        let x = icon_box.max_x() + 10.0;
        let kind = list.rows.borrow()[index as usize].kind.clone();

        match kind {
            Kind::Calc(_, shown) => {
                // A tile with an equals sign, where an app has its icon.
                let tile = icon_box.inset(icon_size * 0.06, icon_size * 0.06);
                set_fill(if is_selected { with_alpha(white(), 0.22) } else { with_alpha(label_color(), 0.1) });
                fill_rounded(tile, tile.size.width * 0.24);
                let glyph = tile.inset(tile.size.width * 0.2, tile.size.width * 0.2);
                draw_glyph(Glyph::Equals, glyph, if is_selected { white() } else { label_color() });
                let hint_font = plain_font(12.0);
                let hint = make_line("↩ Copy", hint_font);
                let hint_width = line_width(hint.get());
                let hint_color = if is_selected { selected_secondary } else { secondary.get().cast_const() };
                draw_line(context, hint.get(), right - hint_width, frame.min_y(), frame.size.height, hint_font, hint_color);
                right -= hint_width + 12.0;
                let result_font: Id = unsafe {
                    msg![cls!(NSFont), monospacedDigitSystemFontOfSize: list.font_size.get() + 2.0, weight: weight_medium()]
                };
                let line = cached_line(list, index as usize, || make_emphasized_line(&shown, result_font, result_font, &[], right - x));
                let color = if is_selected { selected_text } else { label.get().cast_const() };
                draw_line(context, line, x, frame.min_y(), frame.size.height, result_font, color);
            }
            Kind::App(_) | Kind::Note(_) | Kind::Pane(_) => {
                let (indented, icon_file, checked, accessory, detail) = {
                    let rows = list.rows.borrow();
                    let row = &rows[index as usize];
                    (row.indented, row.icon_file.clone(), row.checked, row.accessory, row.detail)
                };
                let shift = if indented { NOTE_INDENT } else { 0.0 };
                let row_icon = icon_box.offset(shift, 0.0);
                let text_x = x + shift;
                if let Kind::App(path) = &kind {
                    draw_icon(path, row_icon, scale, icon_size, context);
                } else if let Some(file) = &icon_file {
                    draw_icon(file, row_icon, scale, icon_size, context); // a page's own icon, Notes' for a result
                } else {
                    // In Settings a note has a small page where an app has its icon.
                    let page = rect(row_icon.mid_x() - 8.0, round(row_icon.mid_y() - 8.0), 16.0, 16.0);
                    draw_glyph(Glyph::Note, page, if is_selected { white() } else { secondary_label_color() });
                }
                if let Some(checked) = checked {
                    let circle = check_rect(frame);
                    draw_check(checked, circle, is_selected);
                    right = circle.min_x() - 12.0;
                }
                if let Some(accessory) = accessory {
                    let button = accessory_rect(accessory, frame, checked.is_some());
                    set_fill(if is_selected { with_alpha(white(), 0.22) } else { with_alpha(label_color(), 0.08) });
                    fill_rounded(button, 6.0);
                    let color = if is_selected { white() } else { secondary_label_color() };
                    draw_label(accessory, button.min_x() + 10.0, button.mid_y(), ACCESSORY_SIZE, weight_medium(), color);
                    right = button.min_x() - 12.0;
                }
                if let Some(detail) = detail {
                    let detail_font = plain_font(12.0);
                    let text = make_line(detail, detail_font);
                    let detail_width = line_width(text.get());
                    let color = if is_selected { selected_secondary } else { secondary.get().cast_const() };
                    draw_line(context, text.get(), right - detail_width, frame.min_y(), frame.size.height, detail_font, color);
                    right -= detail_width + 12.0;
                }
                let line = cached_line(list, index as usize, || {
                    let rows = list.rows.borrow();
                    let row = &rows[index as usize];
                    make_emphasized_line(&row.name, font, bold_font, &row.bold, right - text_x)
                });
                let color = if is_selected { selected_text } else { label.get().cast_const() };
                draw_line(context, line, text_x, frame.min_y(), frame.size.height, font, color);
            }
        }
    }

    // A slim scroll indicator when there are more rows than fit.
    let height = b.size.height;
    let content = content_height(view);
    if content > height + 0.5 {
        let knob = (height * height / content).max(24.0);
        let y = (height - knob) * offset / (content - height);
        set_fill(tertiary_label_color());
        fill_rounded(rect(width - 5.0, y + 2.0, 3.0, knob - 4.0), 1.5);
    }
}

/// A row's line, made on first draw and kept.
fn cached_line(list: &ResultList, index: usize, make: impl FnOnce() -> CFRef<c_void>) -> *mut c_void {
    if let Some(line) = list.rows.borrow()[index].line.as_ref() {
        return line.get();
    }
    let line = make();
    let raw = line.get();
    list.rows.borrow_mut()[index].line = Some(line);
    raw
}

fn draw_icon(path: &str, frame: CGRect, scale: f64, _icon_size: f64, context: *mut CGContext) {
    let Some(icon) = app().popup.icon(path, scale) else { return };
    unsafe {
        CGContextSaveGState(context);
        CGContextSetInterpolationQuality(context, CG_INTERPOLATION_HIGH);
        // The view is flipped; a CGImage is drawn upright by flipping it back within its box.
        CGContextTranslateCTM(context, frame.min_x(), frame.max_y());
        CGContextScaleCTM(context, 1.0, -1.0);
        CGContextDrawImage(context, rect(0.0, 0.0, frame.size.width, frame.size.height), icon.get());
        CGContextRestoreGState(context);
    }
}

/// A filled circle with a check mark for an added app, an empty ring for the others.
fn draw_check(checked: bool, circle: CGRect, on_accent: bool) {
    if checked {
        set_fill(if on_accent { white() } else { accent_color() });
        fill_oval(circle);
        draw_glyph(Glyph::Check, circle.inset(3.0, 3.0), if on_accent { accent_color() } else { white() });
    } else {
        unsafe {
            let ring: Id = msg![cls!(NSBezierPath), bezierPathWithOvalInRect: circle.inset(0.75, 0.75)];
            call![ring, setLineWidth: 1.5f64];
            set_stroke(if on_accent { with_alpha(white(), 0.85) } else { tertiary_label_color() });
            call![ring, stroke];
        }
    }
}

// Mouse

fn row_for(view: Id, event: Id) -> isize {
    row_at(view, location(view, event))
}

unsafe extern "C" fn mouse_moved(view: Id, _: Sel, event: Id) {
    set_hovered(view, row_for(view, event));
}

unsafe extern "C" fn mouse_exited(view: Id, _: Sel, _: Id) {
    set_hovered(view, -1);
}

unsafe extern "C" fn mouse_down(view: Id, _: Sel, event: Id) {
    list(view).pressed.set(row_for(view, event));
}

unsafe extern "C" fn mouse_up(view: Id, _: Sel, event: Id) {
    let list = list(view);
    let p = location(view, event);
    let row = row_at(view, p);
    let pressed = list.pressed.replace(-1);
    if row < 0 || row != pressed {
        return;
    }
    let frame = rect_of_row(view, row as usize);
    let part = {
        let rows = list.rows.borrow();
        let r = &rows[row as usize];
        // The circle sits at the right end of a Settings row; the area around it counts, for easy
        // clicking.
        if r.checked.is_some() && p.x >= frame.max_x() - INSET - 36.0 {
            Part::Check
        } else if r.accessory.is_some_and(|a| accessory_rect(a, frame, r.checked.is_some()).inset(-4.0, -6.0).contains(p)) {
            Part::Accessory
        } else {
            Part::Row
        }
    };
    app().popup.list_did_click(row as usize, part);
}

unsafe extern "C" fn scroll_wheel(view: Id, _: Sel, event: Id) {
    let list = list(view);
    let (precise, delta): (bool, f64) = unsafe { (msg![event, hasPreciseScrollingDeltas], msg![event, scrollingDeltaY]) };
    let delta = if precise { delta } else { delta * list.row_height.get() };
    scroll(view, list.offset.get() - delta);
    set_hovered(view, row_for(view, event)); // the rows moved under the pointer
}

// VoiceOver

unsafe extern "C" fn accessibility_role(_: Id, _: Sel) -> Id {
    unsafe { NSAccessibilityListRole }
}

unsafe extern "C" fn accessibility_label(view: Id, _: Sel) -> Id {
    ns(list(view).accessibility_name.get()).autorelease()
}

unsafe extern "C" fn accessory_action(block: *const Block<usize>) -> bool {
    let index = unsafe { Block::captured(block) };
    if let Some(app) = crate::delegate::try_app() {
        app.popup.list_did_click(index, Part::Accessory);
    }
    true
}

fn elements(view: Id, list: &ResultList) {
    if list.elements.borrow().is_some() {
        return;
    }
    let count = list.rows.borrow().len();
    let mut made = Vec::with_capacity(count);
    for index in 0..count {
        let (role_checkbox, label, checked, accessory) = {
            let rows = list.rows.borrow();
            let row = &rows[index];
            let label = match &row.kind {
                Kind::Calc(_, shown) => format!("Result {shown}. Press Return to copy it."),
                Kind::App(_) => row.name.clone(),
                Kind::Note(_) => format!("{}, a note in Notes", row.name),
                Kind::Pane(_) => format!("{}, in System Settings", row.name),
            };
            (row.checked.is_some(), label, row.checked, row.accessory)
        };
        unsafe {
            let element: Id = msg![cls!(NSAccessibilityElement), new];
            call![element, setAccessibilityRole: if role_checkbox { NSAccessibilityCheckBoxRole } else { NSAccessibilityStaticTextRole }];
            call![element, setAccessibilityParent: view];
            let label = ns(&label);
            call![element, setAccessibilityLabel: label.id()];
            if let Some(checked) = checked {
                let value: Id = msg![cls!(NSNumber), numberWithBool: checked];
                call![element, setAccessibilityValue: value];
            }
            if let Some(accessory) = accessory {
                // VoiceOver offers the row's button as an action of the row.
                let name = ns(accessory);
                let block = Block::on_stack(accessory_action as *const c_void, index);
                let action: Id = msg![cls!(NSAccessibilityCustomAction), alloc];
                let action: Id = msg![action, initWithName: name.id(), handler: block.as_id()];
                let action = Obj::from_owned(action);
                if let Some(action) = &action {
                    let actions: Id = msg![cls!(NSArray), arrayWithObject: action.id()];
                    call![element, setAccessibilityCustomActions: actions];
                }
            }
            call![element, setAccessibilityFrameInParentSpace: rect_of_row(view, index)];
            call![element, setAccessibilitySelected: index as isize == list.selected.get()];
            made.push(Obj::from_owned(element).unwrap_or_else(|| pounce::os::abort()));
        }
    }
    *list.elements.borrow_mut() = Some(made);
}

fn array_of(objects: &[Obj]) -> Id {
    let ids: Vec<Id> = objects.iter().map(|o| o.id()).collect();
    unsafe { msg![cls!(NSArray), arrayWithObjects: ids.as_ptr(), count: ids.len()] }
}

unsafe extern "C" fn accessibility_children(view: Id, _: Sel) -> Id {
    let list = list(view);
    elements(view, list);
    list.elements.borrow().as_ref().map_or(NIL, |e| array_of(e))
}

unsafe extern "C" fn accessibility_selected(view: Id, _: Sel) -> Id {
    let list = list(view);
    elements(view, list);
    let selected = list.selected.get();
    let elements = list.elements.borrow();
    match elements.as_ref() {
        Some(e) if selected >= 0 && (selected as usize) < e.len() => array_of(&e[selected as usize..selected as usize + 1]),
        _ => unsafe { msg![cls!(NSArray), array] },
    }
}

/// Keeps VoiceOver with the selection: the keyboard stays in the search line while the arrows move
/// it.
fn selection_changed_for_accessibility(view: Id, list: &ResultList) {
    let elements = list.elements.borrow();
    let Some(elements) = elements.as_ref() else { return };
    let selected = list.selected.get();
    unsafe {
        for (index, element) in elements.iter().enumerate() {
            call![element, setAccessibilitySelected: index as isize == selected];
        }
        NSAccessibilityPostNotification(view, NSAccessibilitySelectedChildrenChangedNotification);
        let workspace: Id = msg![cls!(NSWorkspace), sharedWorkspace];
        let voice_over: bool = msg![workspace, isVoiceOverEnabled];
        if voice_over && selected >= 0 && (selected as usize) < elements.len() {
            let label: Id = msg![elements[selected as usize], accessibilityLabel];
            if !label.is_null() {
                let priority: Id = msg![cls!(NSNumber), numberWithInteger: NS_ACCESSIBILITY_PRIORITY_HIGH];
                let keys = [NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey];
                let values = [label, priority];
                let info: Id =
                    msg![cls!(NSDictionary), dictionaryWithObjects: values.as_ptr(), forKeys: keys.as_ptr(), count: 2usize];
                NSAccessibilityPostNotificationWithUserInfo(view, NSAccessibilityAnnouncementRequestedNotification, info);
            }
        }
    }
}
