//! The window: opens in the middle of the main display, finds the added apps, notes and pages of
//! System Settings as you type, works out arithmetic, and opens the selected one with Return.
//! Settings (⌘,) open inside the same window.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, OnceCell, RefCell};
use core::ffi::c_void;
use core::ptr;

use pounce::calc;
use pounce::fuzzy::{Haystack, Query, prepare};
use pounce::notes::{Note, NotesError, note_link, read_notes};
use pounce::os::{malloc_zone_pressure_relief, round, uptime_seconds};
use pounce::rank::{Recents, rank};

use crate::catalog::{self, Catalog, NOTES_APP, SYSTEM_SETTINGS_APP, pane_link};
use crate::defaults::{self, Key};
use crate::draw::*;
use crate::list::{self, GUTTER, Kind, Part, ResultRow};
use crate::settings::{self, Listing};
use crate::sys::appkit::*;
use crate::sys::cg::*;
use crate::sys::dispatch::{QOS_CLASS_USER_INITIATED, Queue};
use crate::sys::frameworks::*;
use crate::sys::objc::*;
use crate::{MainThread, app, field, hotkey, tracing};

const WIDTH: f64 = 600.0;
const RADIUS: f64 = 16.0;
const FIELD_HEIGHT: f64 = 56.0;
const ROW_HEIGHT: f64 = 44.0;
const MAX_ROWS: usize = 8;
const SETTINGS_ROW_HEIGHT: f64 = 38.0;
const SETTINGS_VISIBLE_ROWS: f64 = 8.0;
const FOOTER_HEIGHT: f64 = 40.0;
pub const ICON_POINTS: f64 = 28.0;

#[repr(C)]
struct NSEdgeInsets {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}

/// Drawn once into an sRGB bitmap: a mask drawn on demand would be converted by Core Animation for
/// every window.
fn rounded_mask(radius: f64) -> Obj {
    let side = radius * 2.0 + 1.0;
    let scale = 2.0;
    let pixels = (side * scale) as usize;
    unsafe {
        let context = CGBitmapContextCreate(ptr::null_mut(), pixels, pixels, 8, 0, srgb(), CG_IMAGE_ALPHA_PREMULTIPLIED_LAST);
        let fill: *const c_void = msg![black(), CGColor];
        CGContextSetFillColorWithColor(context, fill);
        let path = CGPathCreateWithRoundedRect(rect(0.0, 0.0, pixels as f64, pixels as f64), radius * scale, radius * scale, ptr::null());
        CGContextAddPath(context, path);
        CGContextFillPath(context);
        CFRelease(path.cast());
        let image = CGBitmapContextCreateImage(context);
        CFRelease(context.cast());
        let mask: Id = msg![cls!(NSImage), alloc];
        let mask: Id = msg![mask, initWithCGImage: image, size: size(side, side)];
        CFRelease(image.cast());
        call![mask, setCapInsets: NSEdgeInsets { top: radius, left: radius, bottom: radius, right: radius }];
        call![mask, setResizingMode: NS_IMAGE_RESIZING_MODE_STRETCH];
        Obj::from_owned(mask).unwrap_or_else(|| pounce::os::abort())
    }
}

/// The frosted material of macOS menus, with rounded corners.
fn make_background(content: Id, radius: f64) -> Obj {
    unsafe {
        let frame: CGRect = msg![content, frame];
        let effect: Id = msg![cls!(NSVisualEffectView), alloc];
        let effect: Id = msg![effect, initWithFrame: frame];
        call![effect, setMaterial: NS_VISUAL_EFFECT_MATERIAL_MENU];
        call![effect, setState: NS_VISUAL_EFFECT_STATE_ACTIVE];
        call![effect, setBlendingMode: NS_VISUAL_EFFECT_BLENDING_MODE_BEHIND_WINDOW];
        let mask = rounded_mask(radius);
        call![effect, setMaskImage: mask.id()];
        call![content, setAutoresizingMask: NS_VIEW_WIDTH_SIZABLE | NS_VIEW_HEIGHT_SIZABLE];
        call![effect, addSubview: content];
        Obj::from_owned(effect).unwrap_or_else(|| pounce::os::abort())
    }
}

/// A borderless panel that takes the keyboard without activating Pounce.
fn new_panel(frame: CGRect) -> Obj {
    unsafe {
        let panel: Id = msg![classes().panel, alloc];
        let panel: Id = msg![
            panel,
            initWithContentRect: frame,
            styleMask: NS_WINDOW_STYLE_MASK_BORDERLESS | NS_WINDOW_STYLE_MASK_NONACTIVATING_PANEL,
            backing: NS_BACKING_STORE_BUFFERED,
            defer: true,
        ];
        // A fixed depth and colour space. Left to the screen's, AppKit and Core Animation convert
        // through a fresh ColorSync transform for each new window and keep its lookup table. Pounce
        // draws in 8-bit sRGB anyway.
        call![panel, setDynamicDepthLimit: false];
        call![panel, setDepthLimit: NS_WINDOW_DEPTH_TWENTYFOUR_BIT_RGB];
        let space: Id = msg![cls!(NSColorSpace), sRGBColorSpace];
        call![panel, setColorSpace: space];
        call![panel, setTitle: nsstr!("Pounce")];
        call![panel, setLevel: NS_POP_UP_MENU_WINDOW_LEVEL];
        call![panel, setOpaque: false];
        let clear: Id = msg![cls!(NSColor), clearColor];
        call![panel, setBackgroundColor: clear];
        call![panel, setHasShadow: true];
        call![panel, setAnimationBehavior: NS_WINDOW_ANIMATION_BEHAVIOR_NONE]; // appear and vanish instantly
        call![panel, setReleasedWhenClosed: false];
        call![panel, setHidesOnDeactivate: false];
        call![
            panel,
            setCollectionBehavior: NS_WINDOW_COLLECTION_BEHAVIOR_MOVE_TO_ACTIVE_SPACE
                | NS_WINDOW_COLLECTION_BEHAVIOR_FULL_SCREEN_AUXILIARY
                | NS_WINDOW_COLLECTION_BEHAVIOR_IGNORES_CYCLE
                | NS_WINDOW_COLLECTION_BEHAVIOR_TRANSIENT
        ];
        Obj::from_owned(panel).unwrap_or_else(|| pounce::os::abort())
    }
}

// The classes made here: the window, the flipped content view and the rules.

struct Classes {
    panel: Id,
    flipped: Id,
}

static CLASSES: MainThread<OnceCell<Classes>> = MainThread(OnceCell::new());
static TAKES_KEYBOARD: MainThread<Cell<bool>> = MainThread(Cell::new(true)); // false in the test copy

/// The test copy's window never takes the keyboard.
pub fn set_takes_keyboard(takes: bool) {
    TAKES_KEYBOARD.0.set(takes);
}

fn classes() -> &'static Classes {
    CLASSES.0.get_or_init(|| unsafe {
        let mut d = ClassDecl::new(c"PNPanel", cls!(NSPanel));
        d.method(sel!("canBecomeKeyWindow"), can_become_key as *const c_void, c"B@:");
        d.method(sel!("canBecomeMainWindow"), return_no as *const c_void, c"B@:");
        d.method(sel!("performKeyEquivalent:"), panel_key_equivalent as *const c_void, c"B@:@");
        let panel = d.register();
        let mut d = ClassDecl::new(c"PNFlippedView", cls!(NSView));
        d.method(sel!("isFlipped"), return_yes as *const c_void, c"B@:");
        let flipped = d.register();
        Classes { panel, flipped }
    })
}

unsafe extern "C" fn can_become_key(_: Id, _: Sel) -> bool {
    TAKES_KEYBOARD.0.get()
}

unsafe extern "C" fn panel_key_equivalent(panel: Id, _: Sel, event: Id) -> bool {
    let popup = &app().popup;
    if popup.recording() {
        return msg_super!(panel, cls!(NSPanel), performKeyEquivalent: event); // the shortcut field takes every key
    }
    popup.handle_key_equivalent(event) || msg_super!(panel, cls!(NSPanel), performKeyEquivalent: event)
}

/// A hairline between the parts of the window.
pub struct Rule;

static RULE_CLASS: MainThread<OnceCell<ViewClass>> = MainThread(OnceCell::new());

impl ViewState for Rule {
    fn class() -> &'static ViewClass {
        RULE_CLASS.0.get_or_init(|| unsafe {
            let mut d = canvas_class::<Rule>(c"PNRule");
            d.method(sel!("drawRect:"), rule_draw as *const c_void, c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}");
            register_view(d, cls!(NSView))
        })
    }
}

unsafe extern "C" fn rule_draw(view: Id, _: Sel, _: CGRect) {
    set_fill(separator_color());
    fill_rect(bounds(view));
}

/// How numbers are written where the user lives.
struct NumberStyle {
    locale: String,
    grouping: Obj, // an NSNumberFormatter
    decimal: String,
}

/// A value the completion handlers of NSWorkspace carry across threads.
#[derive(Clone, Copy)]
struct Raw(usize);
unsafe impl Send for Raw {}

fn id_of(cell: &ObjCell) -> Option<Id> {
    let id = cell.get();
    if id.is_null() { None } else { Some(id) }
}

fn trimmed(query: &str) -> &str {
    // Like trimming CharacterSet.whitespaces: spaces of every kind and tabs.
    query.trim_matches(|c: char| {
        matches!(c, '\t' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}')
    })
}

/// The window and everything in it. The window is built only when it opens and torn down when it
/// closes, so a closed Pounce holds no views.
pub struct Popup {
    pub catalog: RefCell<Catalog>,
    recents: RefCell<Recents>,
    panel: ObjCell,
    content: ObjCell,
    field: ObjCell,
    top_rule: ObjCell,
    bottom_rule: ObjCell,
    list: ObjCell,
    page: ObjCell,
    footer: ObjCell,
    is_open: Cell<bool>,
    settings_mode: Cell<bool>,
    removed_here: RefCell<Vec<String>>, // unchecked in Settings this time: kept in the list to check again
    removed_notes_here: RefCell<Vec<Note>>,
    removed_pane_here: Cell<bool>, // so System Settings stays listed, to hold the page to check again
    listing: Cell<Listing>,        // what the list in Settings shows
    notes_in_notes: RefCell<Option<Vec<Note>>>, // every note in Notes, while choosing notes
    notes_in_notes_haystacks: RefCell<Vec<Haystack>>,
    notes_problem: Cell<Option<NotesError>>, // why Notes' database couldn't be read
    notes_reads: Cell<u64>,                  // counts reads of Notes' database: only the latest answer counts
    notes_database: RefCell<String>,         // the test copy reads a test database instead
    chose_with_keys: Cell<bool>, // ↑ ↓ (or Tab, ⌃N, ⌃P…) moved the selection since the results last changed
    left: Cell<f64>,             // the window's top-left corner while it is open
    top: Cell<f64>,
    visible: Cell<CGRect>, // the part of its screen the window may use
    built_in_only: Cell<bool>, // the test copy opens only on a built-in display
    offscreen: Cell<bool>,     // and can keep the window out of sight during long runs
    pasteboard: ObjCell,       // and copies to a pasteboard of its own
    opens_nothing: Cell<bool>, // and opens no apps
    numbers: RefCell<Option<NumberStyle>>,
}

impl Popup {
    pub fn new(catalog: Catalog) -> Popup {
        let saved = defaults::string_array(Key::Recents).unwrap_or_default();
        Popup {
            catalog: RefCell::new(catalog),
            recents: RefCell::new(Recents::from_saved(&saved, 500)),
            panel: ObjCell::new(),
            content: ObjCell::new(),
            field: ObjCell::new(),
            top_rule: ObjCell::new(),
            bottom_rule: ObjCell::new(),
            list: ObjCell::new(),
            page: ObjCell::new(),
            footer: ObjCell::new(),
            is_open: Cell::new(false),
            settings_mode: Cell::new(false),
            removed_here: RefCell::new(Vec::new()),
            removed_notes_here: RefCell::new(Vec::new()),
            removed_pane_here: Cell::new(false),
            listing: Cell::new(Listing::Added),
            notes_in_notes: RefCell::new(None),
            notes_in_notes_haystacks: RefCell::new(Vec::new()),
            notes_problem: Cell::new(None),
            notes_reads: Cell::new(0),
            notes_database: RefCell::new(catalog::notes_database_path()),
            chose_with_keys: Cell::new(false),
            left: Cell::new(0.0),
            top: Cell::new(0.0),
            visible: Cell::new(ZERO_RECT),
            built_in_only: Cell::new(false),
            offscreen: Cell::new(false),
            pasteboard: ObjCell::new(),
            opens_nothing: Cell::new(false),
            numbers: RefCell::new(None),
        }
    }

    // For the test copy.

    pub fn set_built_in_only(&self, on: bool) {
        self.built_in_only.set(on);
    }

    pub fn set_offscreen(&self, on: bool) {
        self.offscreen.set(on);
    }

    pub fn set_opens_nothing(&self, on: bool) {
        self.opens_nothing.set(on);
    }

    pub fn set_pasteboard(&self, board: Obj) {
        self.pasteboard.set(Some(board));
    }

    pub fn set_notes_database(&self, path: &str) {
        *self.notes_database.borrow_mut() = String::from(path);
    }

    /// The pasteboard ⌘C, ⌘X and ⌘V use: the general one, or the test copy's own.
    pub fn pasteboard(&self) -> Id {
        id_of(&self.pasteboard).unwrap_or_else(|| unsafe { msg![cls!(NSPasteboard), generalPasteboard] })
    }

    pub fn is_open(&self) -> bool {
        self.is_open.get()
    }

    pub fn settings_mode(&self) -> bool {
        self.settings_mode.get()
    }

    pub fn panel_view(&self) -> Option<Id> {
        id_of(&self.panel)
    }

    pub fn field_view(&self) -> Option<Id> {
        id_of(&self.field)
    }

    pub fn list_view(&self) -> Option<Id> {
        id_of(&self.list)
    }

    pub fn page_view(&self) -> Option<Id> {
        id_of(&self.page)
    }

    pub fn recording(&self) -> bool {
        self.page_view().is_some_and(settings::recording)
    }

    fn query(&self) -> String {
        self.field_view().map(field::query).unwrap_or_default()
    }

    fn build(&self) {
        if !self.panel.is_nil() {
            return;
        }
        let panel = new_panel(rect(0.0, 0.0, WIDTH, FIELD_HEIGHT));
        unsafe {
            call![panel, setDelegate: app().delegate.id()];
            let content: Id = msg![classes().flipped, alloc];
            let content: Id = msg![content, initWithFrame: rect(0.0, 0.0, WIDTH, FIELD_HEIGHT)];
            let content = Obj::from_owned(content).unwrap_or_else(|| pounce::os::abort());
            let field = field::new();
            call![content, addSubview: field.id()];
            let top_rule = new_canvas(ZERO_RECT, Rule);
            let bottom_rule = new_canvas(ZERO_RECT, Rule);
            call![content, addSubview: top_rule.id()];
            call![content, addSubview: bottom_rule.id()];
            let list = list::new();
            call![content, addSubview: list.id()];
            let background = make_background(content.id(), RADIUS);
            call![panel, setContentView: background.id()];
            self.panel.set(Some(panel));
            self.content.set(Some(content));
            self.field.set(Some(field));
            self.top_rule.set(Some(top_rule));
            self.bottom_rule.set(Some(bottom_rule));
            self.list.set(Some(list));
        }
    }

    fn release_window(&self) {
        if self.is_open.get() {
            return;
        }
        let Some(panel) = self.panel_view() else { return };
        unsafe {
            call![panel, setDelegate: NIL];
            call![panel, setContentView: NIL];
        }
        self.panel.set(None);
        for cell in [&self.content, &self.field, &self.top_rule, &self.bottom_rule, &self.list, &self.page, &self.footer] {
            cell.set(None);
        }
    }

    // Showing

    pub fn toggle(&self) {
        if self.is_open.get() {
            self.close();
        } else {
            self.show(false);
        }
    }

    pub fn show_settings(&self) {
        if self.is_open.get() {
            if !self.settings_mode.get() {
                self.set_settings(true);
            }
            return;
        }
        self.show(true);
    }

    pub fn show(&self, settings: bool) {
        let start = uptime_seconds();
        // The test copy opens only on a built-in display, and nothing opens when there is none.
        let screen = if self.built_in_only.get() { built_in_screen() } else { main_screen() };
        let Some(screen) = screen else { return };
        self.build();
        let Some(panel) = self.panel_view() else { return };
        self.catalog.borrow_mut().refresh_if_changed();
        if let Some(field) = self.field_view() {
            field::clear(field);
        }
        self.settings_mode.set(settings);
        self.reset_settings_list();
        self.apply_mode();
        self.refresh();

        // The search line sits in the middle of the display, both ways; results and settings
        // extend below it, so it never moves while you type. It stays clear of the menu bar and
        // the Dock.
        let (visible, middle): (CGRect, CGRect) = unsafe { (msg![screen, visibleFrame], msg![screen, frame]) };
        self.visible.set(visible);
        let mut left = round(middle.mid_x() - WIDTH / 2.0).max(visible.min_x()).min(visible.max_x() - WIDTH);
        let mut top = round(middle.mid_y() + FIELD_HEIGHT / 2.0).min(visible.max_y());
        if self.offscreen.get() {
            (left, top) = (-30_000.0, 30_000.0);
        }
        self.left.set(left);
        self.top.set(top);
        self.layout();

        self.is_open.set(true);
        unsafe {
            call![panel, orderFrontRegardless];
            if TAKES_KEYBOARD.0.get() {
                call![panel, makeKeyWindow];
            }
            let _: bool = msg![panel, makeFirstResponder: self.field.get()];
        }
        if tracing() {
            unsafe { NSLog(nsstr!("open %.2f ms"), (uptime_seconds() - start) * 1000.0) };
        }
    }

    pub fn close(&self) {
        if !self.is_open.get() {
            return;
        }
        self.is_open.set(false);
        unsafe {
            // Pounce becomes the active app only when it is opened from Finder: hand the keyboard
            // back to the app that had it.
            let application: Id = msg![cls!(NSApplication), sharedApplication];
            let active: bool = msg![application, isActive];
            if active {
                call![application, hide: NIL];
            }
            let panel = self.panel.get();
            if self.recording() && !panel.is_null() {
                let _: bool = msg![panel, makeFirstResponder: self.field.get()]; // ends the recording and registers the shortcut again
            }
            if !panel.is_null() {
                call![panel, close];
            }
        }
        if let Some(list) = self.list_view() {
            list::clear(list);
        }
        if self.settings_mode.get() {
            let mut catalog = self.catalog.borrow_mut();
            catalog.trim_icons();
            catalog.forget_installed();
            drop(catalog);
            self.forget_notes_in_notes();
        }
        // The window goes once AppKit is done with it, then the freed memory goes back to the
        // system.
        Queue::main().run(|| app().popup.release_window());
        Queue::main().run_after(1.0, || {
            if !app().popup.is_open() {
                unsafe { malloc_zone_pressure_relief(ptr::null_mut(), 0) };
            }
        });
    }

    fn set_settings(&self, on: bool) {
        if !on {
            let mut catalog = self.catalog.borrow_mut();
            catalog.trim_icons();
            catalog.forget_installed();
            drop(catalog);
            self.forget_notes_in_notes();
        }
        self.settings_mode.set(on);
        self.reset_settings_list();
        if let Some(field) = self.field_view() {
            field::clear(field);
        }
        self.apply_mode();
        self.refresh();
        self.layout();
        self.focus_field();
    }

    fn focus_field(&self) {
        if let Some(panel) = self.panel_view() {
            let _: bool = unsafe { msg![panel, makeFirstResponder: self.field.get()] };
        }
    }

    /// Settings open on the apps, notes and pages added. Notes' titles are read again then, in case
    /// some changed in Notes.
    fn reset_settings_list(&self) {
        self.listing.set(Listing::Added);
        self.removed_here.borrow_mut().clear();
        self.removed_notes_here.borrow_mut().clear();
        self.removed_pane_here.set(false);
        self.notes_problem.set(None);
        if self.settings_mode.get() && !self.catalog.borrow().notes.is_empty() {
            self.read_notes_in_background();
        }
    }

    fn apply_mode(&self) {
        let (Some(content), Some(field), Some(list)) = (id_of(&self.content), self.field_view(), self.list_view()) else {
            return;
        };
        let settings_mode = self.settings_mode.get();
        if settings_mode && self.page.is_nil() {
            let page = settings::new_page();
            settings::set_return_responder(page.id(), field);
            unsafe { call![content, addSubview: page.id()] };
            let footer = settings::new_footer();
            unsafe { call![content, addSubview: footer.id()] };
            let page_id = page.id();
            self.page.set(Some(page));
            self.footer.set(Some(footer));
            settings::attach(page_id);
        }
        if settings_mode {
            if let Some(page) = self.page_view() {
                settings::refresh(page);
            }
        }
        for cell in [&self.page, &self.footer, &self.bottom_rule] {
            if let Some(view) = id_of(cell) {
                set_hidden(view, !settings_mode);
            }
        }
        field::set_badge(field, if settings_mode { "Settings" } else { "" });
        self.apply_listing_labels();
        if settings_mode {
            list::set_metrics(list, SETTINGS_ROW_HEIGHT, 22.0, 13.0);
        } else {
            list::set_metrics(list, ROW_HEIGHT, ICON_POINTS, 15.0);
        }
    }

    pub fn layout(&self) {
        let (Some(panel), Some(content), Some(field), Some(list)) =
            (self.panel_view(), id_of(&self.content), self.field_view(), self.list_view())
        else {
            return;
        };
        let settings_mode = self.settings_mode.get();
        let mut height = FIELD_HEIGHT;
        set_frame(field, rect(0.0, 0.0, WIDTH, FIELD_HEIGHT));
        let rows = list::count(list);
        let content_height = list::content_height(list);
        let list_height = if settings_mode {
            if rows == 0 { 64.0 } else { content_height.min(SETTINGS_VISIBLE_ROWS * SETTINGS_ROW_HEIGHT + 2.0 * GUTTER) }
        } else if rows > 0 {
            content_height
        } else if !field::query(field).is_empty() {
            44.0 // room for "No match"
        } else {
            0.0
        };
        if let Some(rule) = id_of(&self.top_rule) {
            set_hidden(rule, list_height == 0.0 && !settings_mode);
            set_frame(rule, rect(0.0, FIELD_HEIGHT - 0.5, WIDTH, 1.0));
        }
        let mut list_frame;
        let mut bottom_frame = ZERO_RECT;
        let mut footer_frame = ZERO_RECT;
        let settings_views = (self.page_view(), id_of(&self.footer), id_of(&self.bottom_rule));
        if let (true, (Some(page), Some(_), Some(_))) = (settings_mode, settings_views) {
            let page_height = settings::preferred_height(page);
            set_frame(page, rect(0.0, height, WIDTH, page_height));
            height += page_height;
            list_frame = rect(0.0, height, WIDTH, list_height);
            height += list_height;
            bottom_frame = rect(0.0, height, WIDTH, 1.0);
            footer_frame = rect(0.0, height + 1.0, WIDTH, FOOTER_HEIGHT);
            height += 1.0 + FOOTER_HEIGHT;
        } else {
            list_frame = rect(0.0, height, WIDTH, list_height);
            height += list_height;
        }
        // On a short screen the list gives up rows, and the window moves up, so its bottom (with
        // Add Apps, Remove and Quit in Settings) stays on screen.
        let visible = self.visible.get();
        let mut top = self.top.get();
        if !self.offscreen.get() && visible.size.height > 0.0 {
            let room = visible.size.height - 16.0;
            if height > room {
                let row = if settings_mode { SETTINGS_ROW_HEIGHT } else { ROW_HEIGHT };
                let cut = (height - room).min((list_frame.size.height - row - 2.0 * GUTTER).max(0.0));
                height -= cut;
                list_frame.size.height -= cut;
                bottom_frame.origin.y -= cut;
                footer_frame.origin.y -= cut;
            }
            top = top.max(visible.min_y() + 8.0 + height).min(visible.max_y());
            self.top.set(top);
        }
        set_frame(list, list_frame);
        if let (true, (Some(_), Some(footer), Some(bottom))) = (settings_mode, settings_views) {
            set_frame(bottom, bottom_frame);
            set_frame(footer, footer_frame);
        }
        unsafe {
            call![panel, setFrame: rect(self.left.get(), top - height, WIDTH, height), display: false, animate: false];
        }
        set_frame(content, rect(0.0, 0.0, WIDTH, height));
        list::scroll_to_selection(list);
        unsafe { call![panel, invalidateShadow] };
    }

    // Searching

    /// How numbers are written where the user lives, always with the digits 0–9 (some regions use
    /// other digits, which would be mixed with these). Made again when the region changes.
    fn with_number_style<R>(&self, read: impl FnOnce(Id, &str) -> R) -> R {
        unsafe {
            let current: Id = msg![cls!(NSLocale), currentLocale];
            let identifier = rust_string(msg![current, localeIdentifier]);
            let fresh = self.numbers.borrow().as_ref().is_some_and(|n| n.locale == identifier);
            if !fresh {
                let parts: Id = msg![cls!(NSLocale), componentsFromLocaleIdentifier: ns(&identifier).id()];
                let parts: Id = msg![parts, mutableCopy];
                let parts = Obj::from_owned(parts).unwrap_or_else(|| pounce::os::abort());
                call![parts, setObject: nsstr!("latn"), forKey: nsstr!("numbers")];
                let latin_identifier: Id = msg![cls!(NSLocale), localeIdentifierFromComponents: parts.id()];
                let latin: Id = msg![cls!(NSLocale), localeWithLocaleIdentifier: latin_identifier];
                let formatter: Id = msg![cls!(NSNumberFormatter), new];
                let formatter = Obj::from_owned(formatter).unwrap_or_else(|| pounce::os::abort());
                call![formatter, setLocale: latin];
                call![formatter, setNumberStyle: NS_NUMBER_FORMATTER_DECIMAL_STYLE];
                call![formatter, setMaximumFractionDigits: 0usize];
                let separator: Id = msg![latin, decimalSeparator];
                let mut decimal = if separator.is_null() { String::from(".") } else { rust_string(separator) };
                if decimal != "." && decimal != "," {
                    decimal = String::from(".");
                }
                let grouping = rust_string(msg![formatter, groupingSeparator]);
                if grouping == decimal || grouping.is_empty() {
                    call![formatter, setGroupingSeparator: if decimal == "," { nsstr!(".") } else { nsstr!(",") }];
                }
                *self.numbers.borrow_mut() = Some(NumberStyle { locale: identifier, grouping: formatter, decimal });
            }
            let numbers = self.numbers.borrow();
            let numbers = numbers.as_ref().unwrap_or_else(|| pounce::os::abort());
            read(numbers.grouping.id(), &numbers.decimal)
        }
    }

    fn decimal_separator(&self) -> char {
        self.with_number_style(|_, decimal| decimal.chars().next().unwrap_or('.'))
    }

    /// The result as people write numbers where they live: grouped digits and their decimal
    /// separator.
    fn display(&self, value: f64) -> String {
        let plain = calc::format(value);
        let (sign, whole, rest) = calc::parts(&plain);
        self.with_number_style(|grouping, decimal| {
            let mut grouped = String::from(whole);
            if !rest.contains('e') {
                if let Ok(number) = whole.parse::<i64>() {
                    unsafe {
                        let number: Id = msg![cls!(NSNumber), numberWithLongLong: number];
                        let text: Id = msg![grouping, stringFromNumber: number];
                        if !text.is_null() {
                            grouped = rust_string(text);
                        }
                    }
                }
            }
            let mut shown = String::from(sign);
            shown.push_str(&grouped);
            if let Some(fraction) = rest.strip_prefix('.') {
                shown.push_str(decimal);
                shown.push_str(fraction);
            } else {
                shown.push_str(rest);
            }
            shown
        })
    }

    /// The result for pasting elsewhere: no grouping, the local decimal separator.
    fn plain(&self, value: f64) -> String {
        let text = calc::format(value);
        self.with_number_style(|_, decimal| if decimal == "." { text.clone() } else { text.replace('.', decimal) })
    }

    fn refresh(&self) {
        let (Some(list), Some(field)) = (self.list_view(), self.field_view()) else { return };
        let start = uptime_seconds();
        let query = field::query(field);
        let has_query = !Query::new(&query).is_empty();
        let mut rows: Vec<ResultRow> = Vec::new();
        let settings_mode = self.settings_mode.get();
        if settings_mode {
            if self.listing.get() == Listing::Added && has_query {
                // typing a name starts adding apps
                self.listing.set(Listing::Apps);
                self.apply_listing_labels();
            }
            match self.listing.get() {
                Listing::Added => {
                    rows = self.added_rows();
                    list::set_empty_text(list, "No apps yet. Type a name above to add one.");
                }
                Listing::Apps if !has_query => {
                    let installed = self.catalog.borrow_mut().installed();
                    let catalog = self.catalog.borrow();
                    rows = installed
                        .iter()
                        .map(|app| {
                            let mut row = ResultRow::new(Kind::App(app.path.clone()), app.name.clone());
                            row.checked = Some(catalog.contains(&app.path));
                            row
                        })
                        .collect();
                    list::set_empty_text(list, "No apps found");
                }
                Listing::Apps => {
                    let installed = self.catalog.borrow_mut().installed();
                    let catalog = self.catalog.borrow();
                    let names: Vec<&str> = installed.iter().map(|a| a.name.as_str()).collect();
                    let haystacks: Vec<&Haystack> = installed.iter().map(|a| &a.haystack).collect();
                    rows = rank(&query, &names, &haystacks, &[], 60)
                        .into_iter()
                        .map(|m| {
                            let app = &installed[m.index];
                            let mut row = ResultRow::new(Kind::App(app.path.clone()), app.name.clone());
                            row.bold = m.positions;
                            row.checked = Some(catalog.contains(&app.path));
                            row
                        })
                        .collect();
                    list::set_empty_text(list, &format!("No app named “{}”", trimmed(&query)));
                }
                Listing::Notes => rows = self.notes_rows(&query),
            }
            if let Some(page) = self.page_view() {
                settings::set_app_count(page, self.catalog.borrow().apps.len());
            }
        } else {
            if let Some(value) = calc::evaluate(&query, self.decimal_separator()) {
                rows.push(ResultRow::new(Kind::Calc(value, self.display(value)), String::new()));
            }
            let catalog = self.catalog.borrow();
            let recents = self.recents.borrow();
            let (apps, notes, panes) = (&catalog.apps, &catalog.notes, &catalog.panes);
            // The apps, notes and pages chosen before come first, the most recent first: the
            // previous selection wins.
            let pane_links: Vec<String> = panes.iter().map(|p| p.link()).collect();
            let recency: Vec<Option<usize>> = apps
                .iter()
                .map(|a| recents.place(&a.path))
                .chain(notes.iter().map(|n| recents.place(&n.link)))
                .chain(pane_links.iter().map(|l| recents.place(l)))
                .collect();
            let names: Vec<&str> = apps
                .iter()
                .map(|a| a.name.as_str())
                .chain(notes.iter().map(|n| n.title()))
                .chain(panes.iter().map(|p| p.title.as_str()))
                .collect();
            let haystacks: Vec<&Haystack> = apps
                .iter()
                .map(|a| &a.haystack)
                .chain(notes.iter().map(|n| &n.haystack))
                .chain(panes.iter().map(|p| &p.haystack))
                .collect();
            for m in rank(&query, &names, &haystacks, &recency, MAX_ROWS - rows.len()) {
                let row = if m.index < apps.len() {
                    let app = &apps[m.index];
                    let mut row = ResultRow::new(Kind::App(app.path.clone()), app.name.clone());
                    row.bold = m.positions;
                    row
                } else if m.index < apps.len() + notes.len() {
                    let note = &notes[m.index - apps.len()];
                    let mut row = ResultRow::new(Kind::Note(String::from(note.id())), String::from(note.title()));
                    row.bold = m.positions;
                    row.detail = Some("Notes");
                    row.icon_file = Some(String::from(NOTES_APP));
                    row
                } else {
                    let pane = &panes[m.index - apps.len() - notes.len()];
                    let mut row = ResultRow::new(Kind::Pane(pane.id.clone()), pane.title.clone());
                    row.bold = m.positions;
                    row.detail = Some("System Settings");
                    row.icon_file = Some(pane.icon.clone());
                    row
                };
                rows.push(row);
            }
            let nothing = apps.is_empty() && notes.is_empty() && panes.is_empty();
            list::set_empty_text(
                list,
                if nothing { "No apps added yet. Press ⌘, to add some." } else { "No match. Press ⌘, to add apps." },
            );
        }
        let count = rows.len();
        // In Settings nothing is selected until there is something to look for: the list is for
        // reading first.
        list::set_rows(list, rows, !settings_mode || has_query);
        self.chose_with_keys.set(false); // new results: Return on the top one is no choice
        self.update_footer();
        if tracing() {
            let shown = ns(&query);
            unsafe {
                NSLog(nsstr!("query [%@] %ld rows %.3f ms"), shown.id(), count as isize, (uptime_seconds() - start) * 1000.0)
            };
        }
    }

    /// Settings' own list: the added apps by name; under Notes, with its Choose Notes button, the
    /// added notes; and under System Settings the pages Pounce can open, checked when added. What
    /// was unchecked this time stays, unchecked, until Settings close.
    fn added_rows(&self) -> Vec<ResultRow> {
        let mut catalog = self.catalog.borrow_mut();
        let mut apps: Vec<ResultRow> = catalog
            .apps
            .iter()
            .map(|a| {
                let mut row = ResultRow::new(Kind::App(a.path.clone()), a.name.clone());
                row.checked = Some(true);
                row
            })
            .collect();
        for path in self.removed_here.borrow().iter() {
            if !catalog.contains(path) {
                let mut row = ResultRow::new(Kind::App(path.clone()), catalog::display_name(path));
                row.checked = Some(false);
                apps.push(row);
            }
        }
        let mut notes: Vec<ResultRow> = catalog
            .notes
            .iter()
            .map(|n| {
                let mut row = ResultRow::new(Kind::Note(String::from(n.id())), String::from(n.title()));
                row.checked = Some(true);
                row.indented = true;
                row
            })
            .collect();
        for note in self.removed_notes_here.borrow().iter() {
            if !catalog.contains_note(&note.id) {
                let mut row = ResultRow::new(Kind::Note(note.id.clone()), note.title.clone());
                row.checked = Some(false);
                row.indented = true;
                notes.push(row);
            }
        }
        catalog::sort_by_name(&mut notes, |r| &r.name);
        // Notes or pages added while their app isn't: the app is listed, unchecked, to hold them.
        let is_notes = |row: &ResultRow, catalog: &Catalog| row.path().is_some_and(|p| catalog.is_notes_app(p));
        let is_settings = |row: &ResultRow, catalog: &Catalog| row.path().is_some_and(|p| catalog.is_system_settings_app(p));
        if !notes.is_empty() && !apps.iter().any(|r| is_notes(r, &catalog)) {
            let mut row = ResultRow::new(Kind::App(String::from(NOTES_APP)), catalog::display_name(NOTES_APP));
            row.checked = Some(false);
            apps.push(row);
        }
        if (!catalog.panes.is_empty() || self.removed_pane_here.get()) && !apps.iter().any(|r| is_settings(r, &catalog)) {
            let mut row =
                ResultRow::new(Kind::App(String::from(SYSTEM_SETTINGS_APP)), catalog::display_name(SYSTEM_SETTINGS_APP));
            row.checked = Some(false);
            apps.push(row);
        }
        catalog::sort_by_name(&mut apps, |r| &r.name);
        if let Some(index) = apps.iter().position(|r| is_notes(r, &catalog)) {
            apps[index].accessory = Some("Choose Notes");
            let tail = apps.split_off(index + 1);
            apps.extend(notes);
            apps.extend(tail);
        }
        if let Some(index) = apps.iter().position(|r| is_settings(r, &catalog)) {
            let offered: Vec<(String, String, String)> =
                catalog.offered_panes().iter().map(|p| (p.id.clone(), p.title.clone(), p.icon.clone())).collect();
            let panes: Vec<ResultRow> = offered
                .into_iter()
                .map(|(id, title, icon)| {
                    let checked = catalog.contains_pane(&id);
                    let mut row = ResultRow::new(Kind::Pane(id), title);
                    row.checked = Some(checked);
                    row.indented = true;
                    row.icon_file = Some(icon);
                    row
                })
                .collect();
            let tail = apps.split_off(index + 1);
            apps.extend(panes);
            apps.extend(tail);
        }
        apps
    }

    /// Choose Notes: every note in Notes, the most recently changed first, or the ones matching
    /// what was typed.
    fn notes_rows(&self, query: &str) -> Vec<ResultRow> {
        let Some(list) = self.list_view() else { return Vec::new() };
        let all = self.notes_in_notes.borrow();
        let Some(all) = all.as_ref() else {
            list::set_empty_text(
                list,
                match self.notes_problem.get() {
                    None => "Reading your notes…",
                    Some(NotesError::NoAccess) => "Your notes appear here once Pounce has Full Disk Access",
                    Some(NotesError::Missing) => "Notes has no notes on this Mac yet",
                    Some(NotesError::Unreadable) => "Pounce couldn’t read your notes",
                },
            );
            return Vec::new();
        };
        if all.is_empty() {
            list::set_empty_text(list, "Notes has no notes on this Mac yet");
        } else {
            list::set_empty_text(list, &format!("No note named “{}”", trimmed(query)));
        }
        let catalog = self.catalog.borrow();
        if Query::new(query).is_empty() {
            return all
                .iter()
                .map(|note| {
                    let mut row = ResultRow::new(Kind::Note(note.id.clone()), note.title.clone());
                    row.checked = Some(catalog.contains_note(&note.id));
                    row
                })
                .collect();
        }
        let names: Vec<&str> = all.iter().map(|n| n.title.as_str()).collect();
        let haystacks = self.notes_in_notes_haystacks.borrow();
        let haystacks: Vec<&Haystack> = haystacks.iter().collect();
        rank(query, &names, &haystacks, &[], 60)
            .into_iter()
            .map(|m| {
                let note = &all[m.index];
                let mut row = ResultRow::new(Kind::Note(note.id.clone()), note.title.clone());
                row.bold = m.positions;
                row.checked = Some(catalog.contains_note(&note.id));
                row
            })
            .collect()
    }

    // Notes' database

    /// Reads the notes in Notes off the main thread (with Full Disk Access, macOS may first ask
    /// about it).
    fn read_notes_in_background(&self) {
        let read = self.notes_reads.get() + 1;
        self.notes_reads.set(read);
        let path = self.notes_database.borrow().clone();
        Queue::global(QOS_CLASS_USER_INITIATED).run(move || {
            let result = read_notes(&path);
            Queue::main().run(move || {
                if let Some(app) = crate::delegate::try_app() {
                    app.popup.notes_arrived(result, read);
                }
            });
        });
    }

    fn notes_arrived(&self, result: Result<Vec<Note>, NotesError>, read: u64) {
        if read != self.notes_reads.get() || !self.is_open.get() || !self.settings_mode.get() {
            return;
        }
        let mut changed = self.listing.get() == Listing::Notes;
        match result {
            Ok(notes) => {
                self.notes_problem.set(None);
                if self.catalog.borrow_mut().update_notes(&notes) {
                    changed = true; // titles changed in Notes, deleted notes went
                }
                if self.listing.get() == Listing::Notes {
                    *self.notes_in_notes_haystacks.borrow_mut() = notes.iter().map(|n| prepare(&n.title)).collect();
                    *self.notes_in_notes.borrow_mut() = Some(notes);
                }
            }
            Err(problem) => self.notes_problem.set(Some(problem)),
        }
        if !changed {
            return;
        }
        self.apply_listing_labels();
        self.refresh();
        self.layout();
    }

    fn forget_notes_in_notes(&self) {
        self.notes_reads.set(self.notes_reads.get() + 1); // an answer still on its way is dropped
        *self.notes_in_notes.borrow_mut() = None;
        self.notes_in_notes_haystacks.borrow_mut().clear();
    }

    pub fn query_changed(&self) {
        self.refresh();
        self.layout();
    }

    // Keys

    pub fn run_command(&self, command: Sel) {
        let Some(list) = self.list_view() else { return };
        let selected = list::selected(list);
        let is = |names: &[Sel]| names.contains(&command);
        if is(&[sel!("cancelOperation:")]) {
            if self.settings_mode.get() {
                if !self.query().is_empty() {
                    if let Some(field) = self.field_view() {
                        field::clear(field);
                    }
                    self.query_changed();
                } else if self.listing.get() != Listing::Added {
                    self.set_listing(Listing::Added);
                } else {
                    self.set_settings(false);
                }
            } else {
                self.close();
            }
        } else if is(&[sel!("moveUp:"), sel!("insertBacktab:")]) {
            self.choose(selected - 1);
        } else if is(&[sel!("moveDown:"), sel!("insertTab:")]) {
            self.choose(selected + 1);
        } else if is(&[sel!("moveToBeginningOfDocument:"), sel!("scrollToBeginningOfDocument:")]) {
            self.choose(0);
        } else if is(&[sel!("moveToEndOfDocument:"), sel!("scrollToEndOfDocument:")]) {
            self.choose(list::count(list) as isize - 1);
        } else if is(&[sel!("pageUp:"), sel!("scrollPageUp:")]) {
            self.choose(selected - 8);
        } else if is(&[sel!("pageDown:"), sel!("scrollPageDown:")]) {
            self.choose(selected + 8);
        } else if is(&[sel!("insertNewline:"), sel!("insertLineBreak:")]) {
            // Return opens the selected app. It counts as a choice only when the arrow keys picked
            // it.
            self.activate(selected, self.chose_with_keys.get());
        }
    }

    /// Moves the selection with the keyboard: Return after this is a choice, even back on the
    /// first row.
    fn choose(&self, row: isize) {
        if let Some(list) = self.list_view() {
            list::move_to(list, row);
        }
        self.chose_with_keys.set(true);
    }

    pub fn handle_key_equivalent(&self, event: Id) -> bool {
        let (kind, flags): (usize, usize) = unsafe { (msg![event, type], msg![event, modifierFlags]) };
        if kind != NS_EVENT_TYPE_KEY_DOWN {
            return false;
        }
        let modifiers = flags
            & (NS_EVENT_MODIFIER_FLAG_COMMAND
                | NS_EVENT_MODIFIER_FLAG_SHIFT
                | NS_EVENT_MODIFIER_FLAG_OPTION
                | NS_EVENT_MODIFIER_FLAG_CONTROL);
        if modifiers != NS_EVENT_MODIFIER_FLAG_COMMAND {
            return false;
        }
        let field = self.field_view();
        match hotkey::key_character(event).as_str() {
            "," => self.set_settings(!self.settings_mode.get()),
            "n" if self.settings_mode.get() => {
                // Choose Notes, from the keyboard
                self.set_listing(if self.listing.get() == Listing::Notes { Listing::Added } else { Listing::Notes })
            }
            "q" => crate::delegate::terminate(),
            "w" => self.close(),
            "v" => {
                if let Some(field) = field {
                    field::paste(field);
                }
            }
            "a" => {
                if let Some(field) = field {
                    field::select_all_text(field);
                }
            }
            "x" => {
                if let Some(field) = field {
                    field::copy_selection(field, true);
                }
            }
            "c" => {
                // Selected text in the search line, otherwise the calculator's answer.
                if field.is_some_and(|f| field::copy_selection(f, false)) {
                    return true;
                }
                let value = self.list_view().and_then(|list| {
                    list::with_rows(list, |rows| match rows.first().map(|r| &r.kind) {
                        Some(Kind::Calc(value, _)) => Some(*value),
                        _ => None,
                    })
                });
                if let Some(value) = value {
                    self.copy(&self.plain(value));
                }
            }
            _ => return false,
        }
        true
    }

    // Actions

    /// In Settings a click on a row's circle adds or removes the app, note or page, a click on
    /// Choose Notes lists the notes in Notes, and a click elsewhere selects the row (for Remove);
    /// in the results a click opens it.
    pub fn list_did_click(&self, row: usize, part: Part) {
        if self.settings_mode.get() {
            let Some(list) = self.list_view() else { return };
            let has_accessory = list::with_rows(list, |rows| rows.get(row).is_some_and(|r| r.accessory.is_some()));
            match part {
                Part::Check => self.activate(row as isize, true),
                Part::Accessory if has_accessory => self.set_listing(Listing::Notes),
                Part::Row | Part::Accessory => list::set_selected(list, row as isize),
            }
            return;
        }
        self.activate(row as isize, true); // a click is always a choice
    }

    /// Icons are drawn once, at the size of the results, and scaled down for the smaller rows of
    /// Settings.
    pub fn icon(&self, path: &str, scale: f64) -> Option<CFRef<CGImage>> {
        let image = self.catalog.borrow_mut().icon(path, ICON_POINTS, scale)?;
        Some(unsafe { CFRef::adopt(CFRetain(image.cast()).cast_mut().cast()) })
    }

    /// Opens a result (in Settings: adds or removes the app, note or page). `chosen`: picked with
    /// the arrow keys or a click, not just the top result taken with Return. Only a choice moves it
    /// to the front of the order.
    fn activate(&self, index: isize, chosen: bool) {
        let Some(list) = self.list_view() else { return };
        if index < 0 || index as usize >= list::count(list) {
            return;
        }
        let index = index as usize;
        let (kind, name) = list::with_rows(list, |rows| (rows[index].kind.clone(), rows[index].name.clone()));
        if self.settings_mode.get() {
            match kind {
                Kind::App(path) => {
                    let had = self.catalog.borrow().contains(&path);
                    if had {
                        self.catalog.borrow_mut().remove(&path);
                        self.removed_here.borrow_mut().push(path.clone());
                        self.forget_choice(&path);
                    } else {
                        self.catalog.borrow_mut().add(&path);
                        self.removed_here.borrow_mut().retain(|p| *p != path);
                    }
                    let now = self.catalog.borrow().contains(&path);
                    list::set_checked(list, now, index);
                }
                Kind::Note(id) => {
                    let had = self.catalog.borrow().contains_note(&id);
                    if had {
                        self.catalog.borrow_mut().remove_note(&id);
                        self.removed_notes_here.borrow_mut().push(Note { id: id.clone(), title: name });
                        if let Some(link) = note_link(&id) {
                            self.forget_choice(&link);
                        }
                    } else {
                        self.catalog.borrow_mut().add_note(Note { id: id.clone(), title: name });
                        self.removed_notes_here.borrow_mut().retain(|n| n.id != id);
                    }
                    let now = self.catalog.borrow().contains_note(&id);
                    list::set_checked(list, now, index);
                }
                Kind::Pane(id) => {
                    let had = self.catalog.borrow().contains_pane(&id);
                    if had {
                        self.catalog.borrow_mut().remove_pane(&id);
                        self.removed_pane_here.set(true);
                        self.forget_choice(&pane_link(&id));
                    } else {
                        self.catalog.borrow_mut().add_pane(&id);
                    }
                    let now = self.catalog.borrow().contains_pane(&id);
                    list::set_checked(list, now, index);
                }
                Kind::Calc(..) => return,
            }
            if let Some(page) = self.page_view() {
                settings::set_app_count(page, self.catalog.borrow().apps.len());
            }
            self.update_footer();
            return;
        }
        match kind {
            Kind::Calc(value, _) => {
                self.copy(&self.plain(value));
                self.close();
            }
            Kind::App(path) => {
                if chosen {
                    self.record(&path); // first in line from now on
                }
                self.close();
                if self.opens_nothing.get() {
                    crate::harness_reply(&format!("would open {path}"));
                } else {
                    self.open(&path);
                }
            }
            Kind::Note(id) => {
                let Some(link) = note_link(&id) else { return };
                if chosen {
                    self.record(&link);
                }
                self.close();
                if self.opens_nothing.get() {
                    crate::harness_reply(&format!("would open {link}"));
                } else {
                    open_link(&link);
                }
            }
            Kind::Pane(id) => {
                let link = pane_link(&id);
                if chosen {
                    self.record(&link);
                }
                self.close();
                if self.opens_nothing.get() {
                    crate::harness_reply(&format!("would open {link}"));
                } else {
                    open_link(&link);
                }
            }
        }
    }

    fn record(&self, choice: &str) {
        let mut recents = self.recents.borrow_mut();
        recents.record(choice);
        defaults::set_strings(Key::Recents, recents.paths());
    }

    /// An app, note or page taken out of Pounce loses its place in the order.
    fn forget_choice(&self, choice: &str) {
        let mut recents = self.recents.borrow_mut();
        recents.forget(choice);
        defaults::set_strings(Key::Recents, recents.paths());
    }

    /// Add Apps lists every installed app, Choose Notes every note in Notes; Done (or Esc) goes
    /// back to the added ones.
    pub fn add_or_done(&self) {
        self.set_listing(if self.listing.get() == Listing::Added { Listing::Apps } else { Listing::Added });
    }

    fn set_listing(&self, new: Listing) {
        if !self.settings_mode.get() {
            return;
        }
        self.listing.set(new);
        if let Some(field) = self.field_view() {
            field::clear(field);
        }
        if new == Listing::Notes {
            self.notes_problem.set(None);
            self.read_notes_in_background();
        } else {
            *self.notes_in_notes.borrow_mut() = None; // a title refresh still on its way is welcome
            self.notes_in_notes_haystacks.borrow_mut().clear();
        }
        self.apply_listing_labels();
        self.refresh();
        self.layout();
        self.focus_field();
    }

    fn apply_listing_labels(&self) {
        let settings_mode = self.settings_mode.get();
        let listing = self.listing.get();
        if let Some(field) = self.field_view() {
            field::set_placeholder(
                field,
                match (settings_mode, listing) {
                    (false, _) => "Search",
                    (true, Listing::Added) => "Type an app’s name to add it",
                    (true, Listing::Apps) => "Search apps to add",
                    (true, Listing::Notes) => "Search notes to add",
                },
            );
        }
        if let Some(page) = self.page_view() {
            settings::set_listing(page, listing);
            settings::set_note_count(page, self.notes_in_notes.borrow().as_ref().map(Vec::len));
            settings::set_needs_full_disk_access(
                page,
                settings_mode && listing == Listing::Notes && self.notes_problem.get() == Some(NotesError::NoAccess),
            );
        }
        if let Some(footer) = id_of(&self.footer) {
            settings::set_choosing(footer, listing != Listing::Added);
        }
        if let Some(list) = self.list_view() {
            list::set_accessibility_name(
                list,
                if !settings_mode {
                    "Results"
                } else if listing == Listing::Notes {
                    "Notes"
                } else {
                    "Apps"
                },
            );
        }
    }

    pub fn update_footer(&self) {
        let (Some(list), Some(footer)) = (self.list_view(), id_of(&self.footer)) else { return };
        let selected = list::selected(list);
        let checked = list::with_rows(list, |rows| {
            selected >= 0 && rows.get(selected as usize).is_some_and(|r| r.checked == Some(true))
        });
        settings::set_can_remove(footer, self.settings_mode.get() && checked);
    }

    /// Takes the selected app out of the list. It stays on screen, unchecked, until Settings
    /// close, so a click puts it back.
    pub fn remove_selected(&self) {
        let Some(list) = self.list_view() else { return };
        let selected = list::selected(list);
        let checked = list::with_rows(list, |rows| {
            selected >= 0 && rows.get(selected as usize).is_some_and(|r| r.checked == Some(true))
        });
        if !self.settings_mode.get() || !checked {
            return;
        }
        self.activate(selected, false);
    }

    pub fn copy(&self, text: &str) {
        let board = self.pasteboard();
        let text = ns(text);
        unsafe {
            let _: isize = msg![board, clearContents];
            let _: bool = msg![board, setString: text.id(), forType: NSPasteboardTypeString];
        }
    }

    /// Opens the app, or brings it to the front with its windows if it is already running.
    fn open(&self, path: &str) {
        let start = uptime_seconds();
        unsafe {
            let configuration: Id = msg![cls!(NSWorkspaceOpenConfiguration), configuration];
            call![configuration, setActivates: true];
            let file = ns(path);
            let url: Id = msg![cls!(NSURL), fileURLWithPath: file.id()];
            // The path rides along with the completion handler, which runs once.
            let kept = file.clone();
            let carried = Raw(kept.id() as usize);
            core::mem::forget(kept);
            let block = Block::on_stack(app_opened as *const c_void, carried);
            let workspace: Id = msg![cls!(NSWorkspace), sharedWorkspace];
            call![workspace, openApplicationAtURL: url, configuration: configuration, completionHandler: block.as_id()];
        }
        if tracing() {
            unsafe { NSLog(nsstr!("open app %.2f ms"), (uptime_seconds() - start) * 1000.0) };
        }
    }
}

unsafe extern "C" fn app_opened(block: *const Block<Raw>, _: Id, error: Id) {
    let path = unsafe { Block::captured(block) }.0 as Id;
    if !error.is_null() {
        unsafe {
            let description: Id = msg![error, localizedDescription];
            NSLog(nsstr!("Pounce couldn't open %@: %@"), path, description);
        }
        // The app was deleted or moved since the list was made: say so with the alert sound, and
        // drop it.
        Queue::main().run(|| {
            unsafe { NSBeep() };
            if let Some(app) = crate::delegate::try_app() {
                app.popup.catalog.borrow_mut().refresh_if_changed();
            }
        });
    }
    drop(unsafe { Obj::from_owned(path) });
}

/// Opens Notes on a note, or System Settings on a page, with its link.
fn open_link(link: &str) {
    unsafe {
        let text = ns(link);
        let url: Id = msg![cls!(NSURL), URLWithString: text.id()];
        if url.is_null() {
            return;
        }
        let configuration: Id = msg![cls!(NSWorkspaceOpenConfiguration), configuration];
        call![configuration, setActivates: true];
        let block = Block::on_stack(link_opened as *const c_void, ());
        let workspace: Id = msg![cls!(NSWorkspace), sharedWorkspace];
        call![workspace, openURL: url, configuration: configuration, completionHandler: block.as_id()];
    }
}

unsafe extern "C" fn link_opened(_: *const Block<()>, _: Id, error: Id) {
    if error.is_null() {
        return;
    }
    unsafe {
        let description: Id = msg![error, localizedDescription];
        NSLog(nsstr!("Pounce couldn't open a note or page: %@"), description);
    }
    Queue::main().run(|| unsafe { NSBeep() });
}

fn screen_number(screen: Id) -> Option<u32> {
    unsafe {
        let description: Id = msg![screen, deviceDescription];
        let number: Id = msg![description, objectForKey: nsstr!("NSScreenNumber")];
        let is_number: bool = !number.is_null() && msg![number, isKindOfClass: cls!(NSNumber)];
        if !is_number {
            return None;
        }
        Some(msg![number, unsignedIntValue])
    }
}

fn screens() -> Vec<Id> {
    unsafe {
        let screens: Id = msg![cls!(NSScreen), screens];
        let count: usize = msg![screens, count];
        (0..count).map(|i| msg![screens, objectAtIndex: i]).collect()
    }
}

/// The display with the menu bar (the main display in System Settings › Displays), whatever has
/// the pointer or the focus.
fn main_screen() -> Option<Id> {
    let main = unsafe { CGMainDisplayID() };
    let screens = screens();
    screens.iter().copied().find(|&s| screen_number(s) == Some(main)).or_else(|| screens.first().copied())
}

/// A Mac's built-in display, if it has one and it is on.
pub fn built_in_screen() -> Option<Id> {
    screens().into_iter().find(|&s| screen_number(s).is_some_and(|n| unsafe { CGDisplayIsBuiltin(n) }))
}
