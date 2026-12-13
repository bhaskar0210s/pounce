//! Settings, shown inside the search window itself (⌘,): the shortcut, launch at login and, below
//! them, the apps. Everything is drawn by Pounce: a separate window and the standard controls
//! would cost megabytes for two options.

use alloc::format;
use alloc::string::String;
use core::cell::{Cell, OnceCell, RefCell};
use core::ffi::c_void;

use pounce::os::round;

use crate::defaults::{self, Key};
use crate::draw::*;
use crate::hotkey::{self, carbon_modifiers, shortcut_name};
use crate::sys::appkit::*;
use crate::sys::cg::*;
use crate::sys::frameworks::{CMD_KEY, CF_NUMBER_SINT64_TYPE, CFNumberGetValue};
use crate::sys::objc::*;
use crate::{MainThread, app};

const ROW_SPACING: f64 = 44.0;
const SIDE: f64 = 18.0;
const SECTION_HEIGHT: f64 = 30.0;
const NOTICE_HEIGHT: f64 = 46.0;

// An on/off switch. Flips the moment it is clicked.

pub struct Toggle {
    on: Cell<bool>,
    label: &'static str,
}

static TOGGLE_CLASS: MainThread<OnceCell<ViewClass>> = MainThread(OnceCell::new());

impl ViewState for Toggle {
    fn class() -> &'static ViewClass {
        TOGGLE_CLASS.0.get_or_init(|| unsafe {
            let mut d = canvas_class::<Toggle>(c"PNToggle");
            d.method(sel!("acceptsFirstMouse:"), return_yes as *const c_void, c"B@:@");
            d.method(sel!("drawRect:"), toggle_draw as *const c_void, c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}");
            d.method(sel!("mouseDown:"), toggle_mouse_down as *const c_void, c"v@:@");
            d.method(sel!("isAccessibilityElement"), return_yes as *const c_void, c"B@:");
            d.method(sel!("accessibilityRole"), toggle_role as *const c_void, c"@@:");
            d.method(sel!("accessibilitySubrole"), toggle_subrole as *const c_void, c"@@:");
            d.method(sel!("accessibilityLabel"), toggle_label as *const c_void, c"@@:");
            d.method(sel!("accessibilityValue"), toggle_value as *const c_void, c"@@:");
            d.method(sel!("accessibilityPerformPress"), toggle_press as *const c_void, c"B@:");
            register_view(d, cls!(NSView))
        })
    }
}

fn set_on(view: Id, on: bool) {
    state::<Toggle>(view).on.set(on);
    set_needs_display(view);
}

unsafe extern "C" fn toggle_draw(view: Id, _: Sel, _: CGRect) {
    let on = state::<Toggle>(view).on.get();
    let track = bounds(view);
    let radius = track.size.height / 2.0;
    set_fill(if on { accent_color() } else { with_alpha(label_color(), 0.16) });
    fill_rounded(track, radius);
    let knob = track.size.height - 4.0;
    let circle = rect(if on { track.max_x() - knob - 2.0 } else { 2.0 }, 2.0, knob, knob);
    set_fill(with_alpha(black(), 0.12));
    fill_oval(circle.offset(0.0, 0.5));
    set_fill(white());
    fill_oval(circle);
}

fn flip(view: Id) {
    let toggle = state::<Toggle>(view);
    let on = !toggle.on.get();
    toggle.on.set(on);
    set_needs_display(view);
    let page: Id = unsafe { msg![view, superview] };
    if try_state::<SettingsPage>(page).is_some() {
        set_launch_at_login(page, on);
    }
}

unsafe extern "C" fn toggle_mouse_down(view: Id, _: Sel, _: Id) {
    flip(view);
}

unsafe extern "C" fn toggle_press(view: Id, _: Sel) -> bool {
    flip(view);
    true
}

unsafe extern "C" fn toggle_role(_: Id, _: Sel) -> Id {
    unsafe { NSAccessibilityCheckBoxRole }
}

unsafe extern "C" fn toggle_subrole(_: Id, _: Sel) -> Id {
    unsafe { NSAccessibilitySwitchSubrole }
}

unsafe extern "C" fn toggle_label(view: Id, _: Sel) -> Id {
    ns(state::<Toggle>(view).label).autorelease()
}

unsafe extern "C" fn toggle_value(view: Id, _: Sel) -> Id {
    unsafe { msg![cls!(NSNumber), numberWithBool: state::<Toggle>(view).on.get()] }
}

// A borderless button with a title and an optional glyph, highlighted while the pointer is over it.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    AddOrDone,
    Remove,
    Quit,
}

pub struct FlatButton {
    title: RefCell<String>,
    glyph: Cell<Option<Glyph>>,
    action: Action,
    enabled: Cell<bool>,
    hovered: Cell<bool>,
}

static BUTTON_CLASS: MainThread<OnceCell<ViewClass>> = MainThread(OnceCell::new());

impl ViewState for FlatButton {
    fn class() -> &'static ViewClass {
        BUTTON_CLASS.0.get_or_init(|| unsafe {
            let mut d = canvas_class::<FlatButton>(c"PNFlatButton");
            d.method(sel!("acceptsFirstMouse:"), return_yes as *const c_void, c"B@:@");
            d.method(sel!("mouseEntered:"), button_entered as *const c_void, c"v@:@");
            d.method(sel!("mouseExited:"), button_exited as *const c_void, c"v@:@");
            d.method(sel!("mouseDown:"), ignore_event as *const c_void, c"v@:@");
            d.method(sel!("mouseUp:"), button_mouse_up as *const c_void, c"v@:@");
            d.method(sel!("drawRect:"), button_draw as *const c_void, c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}");
            d.method(sel!("isAccessibilityElement"), return_yes as *const c_void, c"B@:");
            d.method(sel!("accessibilityRole"), button_role as *const c_void, c"@@:");
            d.method(sel!("accessibilityLabel"), button_label as *const c_void, c"@@:");
            d.method(sel!("isAccessibilityEnabled"), button_enabled as *const c_void, c"B@:");
            d.method(sel!("accessibilityPerformPress"), button_press as *const c_void, c"B@:");
            register_view(d, cls!(NSView))
        })
    }
}

fn flat_button(title: &str, glyph: Glyph, tool_tip: &str, action: Action) -> Obj {
    let state = FlatButton {
        title: RefCell::new(String::from(title)),
        glyph: Cell::new(Some(glyph)),
        action,
        enabled: Cell::new(true),
        hovered: Cell::new(false),
    };
    let button = new_canvas(ZERO_RECT, state);
    add_tracking_area(button.id(), NS_TRACKING_MOUSE_ENTERED_AND_EXITED | NS_TRACKING_ACTIVE_ALWAYS | NS_TRACKING_IN_VISIBLE_RECT);
    set_tool_tip(button.id(), tool_tip);
    button
}

fn set_tool_tip(view: Id, tip: &str) {
    let tip = ns(tip);
    unsafe { call![view, setToolTip: tip.id()] };
}

pub fn button_title(view: Id) -> String {
    state::<FlatButton>(view).title.borrow().clone()
}

pub fn button_is_enabled(view: Id) -> bool {
    state::<FlatButton>(view).enabled.get()
}

fn set_enabled(view: Id, enabled: bool) {
    state::<FlatButton>(view).enabled.set(enabled);
    set_needs_display(view);
}

fn fitting_width(view: Id) -> f64 {
    let button = state::<FlatButton>(view);
    text_width(&button.title.borrow(), 12.0, weight_medium()) + if button.glyph.get().is_none() { 20.0 } else { 40.0 }
}

unsafe extern "C" fn ignore_event(_: Id, _: Sel, _: Id) {}

unsafe extern "C" fn button_entered(view: Id, _: Sel, _: Id) {
    state::<FlatButton>(view).hovered.set(true);
    set_needs_display(view);
}

unsafe extern "C" fn button_exited(view: Id, _: Sel, _: Id) {
    state::<FlatButton>(view).hovered.set(false);
    set_needs_display(view);
}

unsafe extern "C" fn button_mouse_up(view: Id, _: Sel, event: Id) {
    let button = state::<FlatButton>(view);
    if button.enabled.get() && bounds(view).contains(location(view, event)) {
        press(button.action);
    }
}

/// Presses a button as VoiceOver does (for the test copy too).
pub fn perform_press(view: Id) {
    let button = state::<FlatButton>(view);
    if button.enabled.get() {
        press(button.action);
    }
}

unsafe extern "C" fn button_press(view: Id, _: Sel) -> bool {
    perform_press(view);
    true
}

unsafe extern "C" fn button_role(_: Id, _: Sel) -> Id {
    unsafe { NSAccessibilityButtonRole }
}

unsafe extern "C" fn button_label(view: Id, _: Sel) -> Id {
    ns(&state::<FlatButton>(view).title.borrow()).autorelease()
}

unsafe extern "C" fn button_enabled(view: Id, _: Sel) -> bool {
    state::<FlatButton>(view).enabled.get()
}

fn press(action: Action) {
    let popup = &app().popup;
    match action {
        Action::AddOrDone => popup.add_or_done(),
        Action::Remove => popup.remove_selected(),
        Action::Quit => crate::delegate::terminate(),
    }
}

unsafe extern "C" fn button_draw(view: Id, _: Sel, _: CGRect) {
    let button = state::<FlatButton>(view);
    let b = bounds(view);
    let (hovered, enabled) = (button.hovered.get(), button.enabled.get());
    if hovered && enabled {
        set_fill(with_alpha(label_color(), 0.08));
        fill_rounded(b, 7.0);
    }
    let color = if !enabled {
        tertiary_label_color()
    } else if hovered {
        label_color()
    } else {
        secondary_label_color()
    };
    let mut x = 10.0;
    if let Some(glyph) = button.glyph.get() {
        draw_glyph(glyph, rect(x, round(b.mid_y() - 7.0), 14.0, 14.0), color);
        x += 22.0;
    }
    draw_label(&button.title.borrow(), x, b.mid_y(), 12.0, weight_medium(), color);
}

/// The name of a macOS shortcut that is on and uses the same keys, so it would get them first:
/// ⌘Space opens the Apps view on a new Mac, and Spotlight has ⌘Space or ⌥⌘Space.
fn system_shortcut_using(key_code: u32, modifiers: u32) -> Option<&'static str> {
    unsafe {
        let suite: Id = msg![cls!(NSUserDefaults), alloc];
        let suite: Id = msg![suite, initWithSuiteName: nsstr!("com.apple.symbolichotkeys")];
        let suite = Obj::from_owned(suite);
        let hot_keys: Id = match &suite {
            Some(suite) => msg![suite.id(), dictionaryForKey: nsstr!("AppleSymbolicHotKeys")],
            None => NIL,
        };
        let entry_for = |key: Id| -> Id { if hot_keys.is_null() { NIL } else { msg![hot_keys, objectForKey: key] } };
        // Shortcuts nobody changed aren't in the file, and Spotlight's factory shortcut is ⌘Space.
        if entry_for(nsstr!("64")).is_null() && key_code == KVK_SPACE as u32 && modifiers == CMD_KEY {
            return Some("Spotlight");
        }
        if hot_keys.is_null() {
            return None;
        }
        let keys: Id = msg![hot_keys, allKeys];
        let count: usize = msg![keys, count];
        for i in 0..count {
            let id: Id = msg![keys, objectAtIndex: i];
            let entry: Id = msg![hot_keys, objectForKey: id];
            if !is_dictionary(entry) {
                continue;
            }
            let enabled: Id = msg![entry, objectForKey: nsstr!("enabled")];
            let on: bool = is_number(enabled) && msg![enabled, boolValue];
            if !on {
                continue;
            }
            let value: Id = msg![entry, objectForKey: nsstr!("value")];
            if !is_dictionary(value) {
                continue;
            }
            let parameters: Id = msg![value, objectForKey: nsstr!("parameters")];
            let is_array: bool = !parameters.is_null() && msg![parameters, isKindOfClass: cls!(NSArray)];
            if !is_array {
                continue;
            }
            let count: usize = msg![parameters, count];
            let numbers: alloc::vec::Vec<Option<i64>> = (0..count)
                .map(|i| {
                    let n: Id = msg![parameters, objectAtIndex: i];
                    is_number(n).then(|| {
                        let mut v: i64 = 0;
                        CFNumberGetValue(n.cast_const().cast(), CF_NUMBER_SINT64_TYPE, (&raw mut v).cast());
                        v
                    })
                })
                .collect();
            if numbers.len() != 3 || numbers.iter().any(Option::is_none) {
                continue;
            }
            let (key, flags) = (numbers[1].unwrap_or(0), numbers[2].unwrap_or(0));
            if key != key_code as i64 || carbon_modifiers(flags.max(0) as usize) != modifiers {
                continue;
            }
            let name = rust_string(id);
            return Some(match name.as_str() {
                "64" => "Spotlight",
                "65" => "Finder search",
                "160" => "the Apps view",
                "60" | "61" => "input source switching",
                _ => "a macOS shortcut",
            });
        }
        None
    }
}

fn is_dictionary(object: Id) -> bool {
    !object.is_null() && unsafe { msg![object, isKindOfClass: cls!(NSDictionary)] }
}

fn is_number(object: Id) -> bool {
    !object.is_null() && unsafe { msg![object, isKindOfClass: cls!(NSNumber)] }
}

/// What the list in Settings shows: the apps, notes and pages added, every installed app, or
/// every note in Notes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    Added,
    Apps,
    Notes,
}

const FULL_DISK_ACCESS_SETTINGS: &str = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AllFiles";

// The shortcut and launch at login, with a note when the shortcut can't work, and the heading of
// the list.

pub struct SettingsPage {
    shortcut: Obj,
    login: Obj,
    notice: RefCell<Option<(String, String)>>,
    app_count: Cell<usize>,
    listing: Cell<Listing>,
    note_count: Cell<Option<usize>>, // the notes in Notes, once read
    needs_full_disk_access: Cell<bool>, // while choosing notes without access to Notes' database
    attached: Cell<bool>,               // in the window: a taller or shorter page moves what is below it
}

static PAGE_CLASS: MainThread<OnceCell<ViewClass>> = MainThread(OnceCell::new());

impl ViewState for SettingsPage {
    fn class() -> &'static ViewClass {
        PAGE_CLASS.0.get_or_init(|| unsafe {
            let mut d = canvas_class::<SettingsPage>(c"PNSettingsPage");
            d.method(sel!("drawRect:"), page_draw as *const c_void, c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}");
            d.method(sel!("setFrameSize:"), page_set_frame_size as *const c_void, c"v@:{CGSize=dd}");
            d.method(sel!("mouseDown:"), page_mouse_down as *const c_void, c"v@:@");
            d.method(sel!("accessibilityRole"), page_role as *const c_void, c"@@:");
            d.method(sel!("accessibilityLabel"), page_label as *const c_void, c"@@:");
            register_view(d, cls!(NSView))
        })
    }
}

/// A new settings page (+1).
pub fn new_page() -> Obj {
    let (key_code, modifiers) = hotkey::saved();
    let shortcut = hotkey::shortcut_field(key_code, modifiers);
    let login = new_canvas(ZERO_RECT, Toggle { on: Cell::new(false), label: "Launch at login" });
    let (shortcut_id, login_id) = (shortcut.id(), login.id());
    let state = SettingsPage {
        shortcut,
        login,
        notice: RefCell::new(None),
        app_count: Cell::new(0),
        listing: Cell::new(Listing::Added),
        note_count: Cell::new(None),
        needs_full_disk_access: Cell::new(false),
        attached: Cell::new(false),
    };
    let page = new_canvas(ZERO_RECT, state);
    unsafe {
        call![page, addSubview: shortcut_id];
        call![page, addSubview: login_id];
    }
    refresh(page.id());
    page
}

/// The page is in the window: from now on a notice that comes or goes lays the window out again.
pub fn attach(view: Id) {
    state::<SettingsPage>(view).attached.set(true);
}

pub fn recording(view: Id) -> bool {
    hotkey::recording(state::<SettingsPage>(view).shortcut.id())
}

/// Gets the keyboard back after a shortcut is recorded.
pub fn set_return_responder(view: Id, responder: Id) {
    hotkey::set_return_responder(state::<SettingsPage>(view).shortcut.id(), responder);
}

pub fn preferred_height(view: Id) -> f64 {
    let page = state::<SettingsPage>(view);
    6.0 + 2.0 * ROW_SPACING + if page.notice.borrow().is_none() { 0.0 } else { NOTICE_HEIGHT } + SECTION_HEIGHT
}

pub fn set_app_count(view: Id, count: usize) {
    state::<SettingsPage>(view).app_count.set(count);
    set_needs_display(view);
}

pub fn set_listing(view: Id, listing: Listing) {
    state::<SettingsPage>(view).listing.set(listing);
    set_needs_display(view);
}

pub fn set_note_count(view: Id, count: Option<usize>) {
    state::<SettingsPage>(view).note_count.set(count);
    set_needs_display(view);
}

pub fn set_needs_full_disk_access(view: Id, needs: bool) {
    let page = state::<SettingsPage>(view);
    if page.needs_full_disk_access.replace(needs) != needs {
        refresh(view);
    }
}

pub fn needs_full_disk_access(view: Id) -> bool {
    state::<SettingsPage>(view).needs_full_disk_access.get()
}

pub fn refresh(view: Id) {
    let page = state::<SettingsPage>(view);
    set_on(page.login.id(), crate::delegate::login_item_status() == SM_APP_SERVICE_STATUS_ENABLED);
    let previous = page.notice.borrow().as_ref().map(|n| n.0.clone());
    let (key_code, modifiers) = hotkey::shortcut(page.shortcut.id());
    let recording = hotkey::recording(page.shortcut.id());
    let name = || shortcut_name(key_code, modifiers);
    let notice = if page.needs_full_disk_access.get() {
        Some((
            String::from("Pounce needs Full Disk Access to list your notes."),
            String::from("Click here and turn on Pounce in Full Disk Access. Pounce reads only the titles of your notes."),
        ))
    } else if let Some(owner) = (!recording).then(|| system_shortcut_using(key_code, modifiers)).flatten() {
        Some((
            format!("{} still opens {}.", name(), owner),
            String::from("Click here and turn it off in Keyboard Shortcuts, or choose another shortcut above."),
        ))
    } else if !recording && !hotkey::registered() && !hotkey::testing() {
        Some((format!("Another app is using {}.", name()), String::from("Click the shortcut to choose another one.")))
    } else {
        None
    };
    let changed = notice.as_ref().map(|n| &n.0) != previous.as_ref();
    *page.notice.borrow_mut() = notice;
    layout_controls(view, page);
    set_needs_display(view);
    if changed && page.attached.get() {
        app().popup.layout();
    }
}

unsafe extern "C" fn page_set_frame_size(view: Id, _: Sel, size: CGSize) {
    let () = msg_super!(view, cls!(NSView), setFrameSize: size);
    if let Some(page) = try_state::<SettingsPage>(view) {
        layout_controls(view, page);
    }
}

fn layout_controls(view: Id, page: &SettingsPage) {
    let width = bounds(view).size.width;
    let top = 6.0;
    set_frame(page.shortcut.id(), rect(width - SIDE - 118.0, top + round((ROW_SPACING - 26.0) / 2.0), 118.0, 26.0));
    set_frame(page.login.id(), rect(width - SIDE - 34.0, top + ROW_SPACING + round((ROW_SPACING - 20.0) / 2.0), 34.0, 20.0));
}

unsafe extern "C" fn page_draw(view: Id, _: Sel, _: CGRect) {
    let page = state::<SettingsPage>(view);
    let width = bounds(view).size.width;
    let mut y = 6.0;
    draw_label("Shortcut", SIDE, y + ROW_SPACING / 2.0, 13.0, weight_regular(), label_color());
    set_fill(separator_color());
    fill_rect(rect(SIDE, y + ROW_SPACING - 0.5, width - 2.0 * SIDE, 1.0));
    y += ROW_SPACING;
    draw_label("Launch at login", SIDE, y + ROW_SPACING / 2.0, 13.0, weight_regular(), label_color());
    y += ROW_SPACING;
    if let Some((title, detail)) = page.notice.borrow().as_ref() {
        let frame = rect(SIDE - 8.0, y + 2.0, width - 2.0 * SIDE + 16.0, NOTICE_HEIGHT - 6.0);
        let orange: Id = unsafe { msg![cls!(NSColor), systemOrangeColor] };
        set_fill(with_alpha(orange, 0.12));
        fill_rounded(frame, 8.0);
        draw_label(title, SIDE, frame.min_y() + 13.0, 12.0, weight_semibold(), orange);
        draw_label(detail, SIDE, frame.min_y() + 28.0, 11.0, weight_regular(), secondary_label_color());
        y += NOTICE_HEIGHT;
    }
    let heading = match page.listing.get() {
        Listing::Added => match page.app_count.get() {
            0 => String::from("Your apps"),
            count => format!("Your apps · {count}"),
        },
        Listing::Apps => String::from("All apps"),
        Listing::Notes => match page.note_count.get() {
            Some(count) => format!("Notes · {count}"),
            None => String::from("Notes"),
        },
    };
    let hint = if page.listing.get() != Listing::Added {
        "Click a circle or press Return to add or remove"
    } else {
        "Add Apps, or type a name, to add more"
    };
    let mid = y + SECTION_HEIGHT / 2.0 + 4.0;
    draw_label(&heading, SIDE, mid, 11.0, weight_semibold(), secondary_label_color());
    draw_label(hint, width - SIDE - text_width(hint, 11.0, weight_regular()), mid, 11.0, weight_regular(), tertiary_label_color());
}

unsafe extern "C" fn page_mouse_down(view: Id, _: Sel, event: Id) {
    let page = state::<SettingsPage>(view);
    if page.notice.borrow().is_none() {
        return;
    }
    let p = location(view, event);
    let top = 6.0 + 2.0 * ROW_SPACING;
    if !(p.y > top && p.y < top + NOTICE_HEIGHT) {
        return;
    }
    let (key_code, modifiers) = hotkey::shortcut(page.shortcut.id());
    if page.needs_full_disk_access.get() {
        open_url(FULL_DISK_ACCESS_SETTINGS);
    } else if system_shortcut_using(key_code, modifiers).is_some() {
        open_url("x-apple.systempreferences:com.apple.Keyboard-Settings.extension");
    }
}

pub fn open_url(link: &str) {
    unsafe {
        let link = ns(link);
        let url: Id = msg![cls!(NSURL), URLWithString: link.id()];
        if url.is_null() {
            return;
        }
        let workspace: Id = msg![cls!(NSWorkspace), sharedWorkspace];
        let _: bool = msg![workspace, openURL: url];
    }
}

fn set_launch_at_login(view: Id, on: bool) {
    defaults::set_bool(Key::LaunchAtLogin, on);
    crate::delegate::set_login_item(on);
    set_on(state::<SettingsPage>(view).login.id(), crate::delegate::login_item_status() == SM_APP_SERVICE_STATUS_ENABLED);
}

unsafe extern "C" fn page_role(_: Id, _: Sel) -> Id {
    unsafe { NSAccessibilityGroupRole }
}

unsafe extern "C" fn page_label(_: Id, _: Sel) -> Id {
    nsstr!("Pounce Settings")
}

// The bottom of the settings: Add Apps (Done while choosing apps or notes) and Remove for the list
// above, and Quit.

pub struct SettingsFooter {
    add: Obj,
    remove: Obj,
    quit: Obj,
}

static FOOTER_CLASS: MainThread<OnceCell<ViewClass>> = MainThread(OnceCell::new());

impl ViewState for SettingsFooter {
    fn class() -> &'static ViewClass {
        FOOTER_CLASS.0.get_or_init(|| unsafe {
            let mut d = canvas_class::<SettingsFooter>(c"PNSettingsFooter");
            d.method(sel!("setFrameSize:"), footer_set_frame_size as *const c_void, c"v@:{CGSize=dd}");
            d.method(sel!("accessibilityRole"), page_role as *const c_void, c"@@:");
            register_view(d, cls!(NSView))
        })
    }
}

/// A new footer (+1).
pub fn new_footer() -> Obj {
    let add = flat_button("Add Apps", Glyph::Plus, "Find installed apps to add", Action::AddOrDone);
    let remove = flat_button("Remove", Glyph::Minus, "Remove the selected item from Pounce", Action::Remove);
    set_enabled(remove.id(), false);
    let version = crate::delegate::bundle_version();
    let quit = flat_button("Quit", Glyph::Power, &format!("Quit Pounce {version} (⌘Q)"), Action::Quit);
    let ids = [add.id(), remove.id(), quit.id()];
    let footer = new_canvas(ZERO_RECT, SettingsFooter { add, remove, quit });
    for id in ids {
        unsafe { call![footer, addSubview: id] };
    }
    footer
}

/// Remove works on the selected app, note or page, when it is one of the added ones.
pub fn set_can_remove(view: Id, can: bool) {
    set_enabled(state::<SettingsFooter>(view).remove.id(), can);
}

pub fn set_choosing(view: Id, choosing: bool) {
    let add = state::<SettingsFooter>(view).add.id();
    let button = state::<FlatButton>(add);
    *button.title.borrow_mut() = String::from(if choosing { "Done" } else { "Add Apps" });
    button.glyph.set(Some(if choosing { Glyph::Check } else { Glyph::Plus }));
    set_tool_tip(add, if choosing { "Back to your apps" } else { "Find installed apps to add" });
    set_needs_display(add);
}

/// The footer's buttons, for the test copy.
pub fn buttons(view: Id) -> [Id; 3] {
    let footer = state::<SettingsFooter>(view);
    [footer.add.id(), footer.remove.id(), footer.quit.id()]
}

unsafe extern "C" fn footer_set_frame_size(view: Id, _: Sel, new_size: CGSize) {
    let () = msg_super!(view, cls!(NSView), setFrameSize: new_size);
    let Some(footer) = try_state::<SettingsFooter>(view) else { return };
    let height = new_size.height - 12.0;
    // As wide as its longer title, so Remove stays put when Add Apps turns into Done.
    let add_width = fitting_width(footer.add.id()).max(text_width("Add Apps", 12.0, weight_medium()) + 40.0);
    set_frame(footer.add.id(), rect(8.0, 6.0, add_width, height));
    set_frame(footer.remove.id(), rect(8.0 + add_width + 2.0, 6.0, fitting_width(footer.remove.id()), height));
    let quit_width = fitting_width(footer.quit.id());
    set_frame(footer.quit.id(), rect(new_size.width - 8.0 - quit_width, 6.0, quit_width, height));
}
