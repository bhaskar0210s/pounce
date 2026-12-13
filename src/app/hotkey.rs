//! The global shortcut (a Carbon hot key, which needs no special permission) and the field that
//! records a new one.

use alloc::format;
use alloc::string::String;
use core::cell::{Cell, OnceCell, RefCell};
use core::ffi::c_void;
use core::ptr;

use crate::defaults::{self, Key};
use crate::draw::*;
use crate::sys::appkit::*;
use crate::sys::cg::*;
use crate::sys::frameworks::*;
use crate::sys::objc::*;
use pounce::os::round;

use crate::{MainThread, app, tracing};

struct HotKey {
    hot_key: Cell<*mut c_void>,
    handler: Cell<*mut c_void>,
    testing: Cell<bool>, // the test copy never registers the shortcut, on purpose
}

static HOT_KEY: MainThread<HotKey> = MainThread(HotKey {
    hot_key: Cell::new(ptr::null_mut()),
    handler: Cell::new(ptr::null_mut()),
    testing: Cell::new(false),
});

/// The test copy: the shortcut stays unregistered and Settings don't warn about it.
pub fn set_testing() {
    HOT_KEY.0.testing.set(true);
}

pub fn testing() -> bool {
    HOT_KEY.0.testing.get()
}

unsafe extern "C" fn hot_key_pressed(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> OSStatus {
    app().popup.toggle();
    0
}

pub fn register(key_code: u32, modifiers: u32) -> bool {
    let state = &HOT_KEY.0;
    unsafe {
        if state.handler.get().is_null() {
            let spec = EventTypeSpec { event_class: K_EVENT_CLASS_KEYBOARD, event_kind: K_EVENT_HOT_KEY_PRESSED };
            let mut handler = ptr::null_mut();
            InstallEventHandler(GetApplicationEventTarget(), hot_key_pressed, 1, &spec, ptr::null_mut(), &mut handler);
            state.handler.set(handler);
        }
        unregister();
        let id = EventHotKeyID { signature: 0x706E_6365, id: 1 }; // 'pnce'
        let mut hot_key = ptr::null_mut();
        let ok = RegisterEventHotKey(key_code, modifiers, id, GetApplicationEventTarget(), 0, &mut hot_key) == 0;
        state.hot_key.set(if ok { hot_key } else { ptr::null_mut() });
        if tracing() {
            let name = ns(&shortcut_name(key_code, modifiers));
            NSLog(nsstr!("shortcut %@ %@"), name.id(), if ok { nsstr!("registered") } else { nsstr!("not registered") });
        }
        ok
    }
}

/// Whether the shortcut is held right now.
pub fn registered() -> bool {
    !HOT_KEY.0.hot_key.get().is_null()
}

pub fn unregister() {
    let state = &HOT_KEY.0;
    let hot_key = state.hot_key.replace(ptr::null_mut());
    if !hot_key.is_null() {
        unsafe { UnregisterEventHotKey(hot_key) };
    }
}

pub const DEFAULT_KEY: (u32, u32) = (KVK_SPACE as u32, CMD_KEY);

/// The shortcut in the settings, or ⌘Space when what is saved there isn't one Pounce understands.
pub fn saved() -> (u32, u32) {
    if !defaults::has(Key::HotKeyCode) {
        return DEFAULT_KEY;
    }
    let key_code = defaults::integer(Key::HotKeyCode);
    let modifiers = defaults::integer(Key::HotKeyModifiers);
    let known = (CMD_KEY | SHIFT_KEY | OPTION_KEY | CONTROL_KEY) as isize;
    if !(0..=0x7F).contains(&key_code) || modifiers & !known != 0 || !allowed(key_code as u32, modifiers as u32) {
        return DEFAULT_KEY;
    }
    (key_code as u32, modifiers as u32)
}

/// Whether a shortcut may become the global one. It must not take over typing or other apps'
/// shortcuts: a key needs ⌘ with another modifier (⌥⌘L, ⇧⌘L) or ⌃⌥ (⌃⌥L), because ⌘L belongs to
/// apps, ⌥L types a character and ⌃L is a text-editing key. Space only needs one: ⌘Space, ⌥Space
/// and ⌃Space are the usual ways to open a launcher, except ⌃⌘Space, which opens Emoji & Symbols.
/// Function keys need none.
pub fn allowed(key_code: u32, modifiers: u32) -> bool {
    if key_code <= 0xFFFF && is_function_key(key_code as u16) {
        return true;
    }
    let command = modifiers & CMD_KEY != 0;
    let control = modifiers & CONTROL_KEY != 0;
    let option = modifiers & OPTION_KEY != 0;
    let shift = modifiers & SHIFT_KEY != 0;
    if key_code == KVK_SPACE as u32 {
        return (command || control || option) && !(command && control && !option && !shift);
    }
    (command && (control || option || shift)) || (control && option)
}

fn is_function_key(key: u16) -> bool {
    KVK_FUNCTION_KEYS.contains(&key)
}

fn key_name(key_code: u32) -> String {
    let code = key_code as u16;
    let special = match code {
        KVK_RETURN => Some("↩"),
        KVK_ANSI_KEYPAD_ENTER => Some("⌤"),
        KVK_TAB => Some("⇥"),
        KVK_SPACE => Some("Space"),
        KVK_DELETE => Some("⌫"),
        KVK_FORWARD_DELETE => Some("⌦"),
        KVK_ESCAPE => Some("⎋"),
        KVK_LEFT_ARROW => Some("←"),
        KVK_RIGHT_ARROW => Some("→"),
        KVK_UP_ARROW => Some("↑"),
        KVK_DOWN_ARROW => Some("↓"),
        KVK_HOME => Some("↖"),
        KVK_END => Some("↘"),
        KVK_PAGE_UP => Some("⇞"),
        KVK_PAGE_DOWN => Some("⇟"),
        _ => None,
    };
    if let Some(name) = special {
        return String::from(name);
    }
    if key_code <= 0xFFFF {
        if let Some(i) = KVK_FUNCTION_KEYS.iter().position(|&k| k == code) {
            return format!("F{}", i + 1);
        }
    }
    // Everything else: ask the keyboard layout which character the key types.
    let mut name = String::new();
    unsafe {
        let source = CFRef::adopt(TISCopyCurrentASCIICapableKeyboardLayoutInputSource());
        if !source.is_null() {
            let data = TISGetInputSourceProperty(source.get(), kTISPropertyUnicodeKeyLayoutData);
            if !data.is_null() {
                let layout = CFDataGetBytePtr(data);
                if !layout.is_null() {
                    let mut dead_keys: u32 = 0;
                    let mut chars = [0u16; 4];
                    let mut length: usize = 0;
                    UCKeyTranslate(
                        layout,
                        key_code as u16,
                        K_UC_KEY_ACTION_DISPLAY,
                        0,
                        LMGetKbdType() as u32,
                        0, // no options
                        &mut dead_keys,
                        4,
                        &mut length,
                        chars.as_mut_ptr(),
                    );
                    if length > 0 {
                        name = from_utf16(&chars[..length.min(4)]).to_uppercase();
                    }
                }
            }
        }
    }
    if name.is_empty() { format!("Key {key_code}") } else { name }
}

fn modifier_names(modifiers: u32) -> String {
    let mut s = String::new();
    if modifiers & CONTROL_KEY != 0 {
        s.push('⌃');
    }
    if modifiers & OPTION_KEY != 0 {
        s.push('⌥');
    }
    if modifiers & SHIFT_KEY != 0 {
        s.push('⇧');
    }
    if modifiers & CMD_KEY != 0 {
        s.push('⌘');
    }
    s
}

pub fn carbon_modifiers(flags: usize) -> u32 {
    let mut modifiers = 0;
    if flags & NS_EVENT_MODIFIER_FLAG_COMMAND != 0 {
        modifiers |= CMD_KEY;
    }
    if flags & NS_EVENT_MODIFIER_FLAG_SHIFT != 0 {
        modifiers |= SHIFT_KEY;
    }
    if flags & NS_EVENT_MODIFIER_FLAG_OPTION != 0 {
        modifiers |= OPTION_KEY;
    }
    if flags & NS_EVENT_MODIFIER_FLAG_CONTROL != 0 {
        modifiers |= CONTROL_KEY;
    }
    modifiers
}

/// The key an event's shortcut refers to, such as "c" for ⌘C, also on non-Latin keyboard layouts.
pub fn key_character(event: Id) -> String {
    unsafe {
        let characters: Id = msg![event, charactersIgnoringModifiers];
        if !characters.is_null() {
            let lower: Id = msg![characters, lowercaseString];
            let text = rust_string(lower);
            let mut scalars = text.chars();
            if let (Some(c), None) = (scalars.next(), scalars.next()) {
                if c.is_ascii() {
                    return text;
                }
            }
        }
        // Non-Latin layouts: use the key's letter in the ASCII-capable layout, as menus do.
        let key: u16 = msg![event, keyCode];
        key_name(key as u32).to_lowercase()
    }
}

pub fn shortcut_name(key_code: u32, modifiers: u32) -> String {
    let mut name = modifier_names(modifiers);
    if key_code == KVK_SPACE as u32 && modifiers != 0 {
        name.push_str("Space");
    } else {
        name.push_str(&key_name(key_code));
    }
    name
}

/// A field that records a new shortcut when clicked.
pub struct ShortcutField {
    key_code: Cell<u32>,
    modifiers: Cell<u32>,
    recording: Cell<bool>,
    return_responder: RefCell<Option<WeakObj>>, // gets the keyboard back after recording
    live: Cell<u32>,                             // modifiers held while recording
}

static CLASS: MainThread<OnceCell<ViewClass>> = MainThread(OnceCell::new());

impl ViewState for ShortcutField {
    fn class() -> &'static ViewClass {
        CLASS.0.get_or_init(|| unsafe {
            let mut d = canvas_class::<ShortcutField>(c"PNShortcutField");
            d.method(sel!("acceptsFirstResponder"), return_yes as *const c_void, c"B@:");
            d.method(sel!("acceptsFirstMouse:"), return_yes as *const c_void, c"B@:@");
            d.method(sel!("drawRect:"), draw as *const c_void, c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}");
            d.method(sel!("mouseDown:"), mouse_down as *const c_void, c"v@:@");
            d.method(sel!("resignFirstResponder"), resign_first_responder as *const c_void, c"B@:");
            d.method(sel!("flagsChanged:"), flags_changed as *const c_void, c"v@:@");
            d.method(sel!("performKeyEquivalent:"), perform_key_equivalent as *const c_void, c"B@:@");
            d.method(sel!("keyDown:"), key_down as *const c_void, c"v@:@");
            d.method(sel!("isAccessibilityElement"), return_yes as *const c_void, c"B@:");
            d.method(sel!("accessibilityRole"), accessibility_role as *const c_void, c"@@:");
            d.method(sel!("accessibilityLabel"), accessibility_label as *const c_void, c"@@:");
            d.method(sel!("accessibilityValue"), accessibility_value as *const c_void, c"@@:");
            d.method(sel!("accessibilityPerformPress"), accessibility_press as *const c_void, c"B@:");
            register_view(d, cls!(NSView))
        })
    }
}

/// A new shortcut field (+1) showing `key_code` and `modifiers`.
pub fn shortcut_field(key_code: u32, modifiers: u32) -> Obj {
    new_canvas(
        ZERO_RECT,
        ShortcutField {
            key_code: Cell::new(key_code),
            modifiers: Cell::new(modifiers),
            recording: Cell::new(false),
            return_responder: RefCell::new(None),
            live: Cell::new(0),
        },
    )
}

pub fn recording(view: Id) -> bool {
    state::<ShortcutField>(view).recording.get()
}

pub fn set_return_responder(view: Id, responder: Id) {
    *state::<ShortcutField>(view).return_responder.borrow_mut() = Some(WeakObj::new(responder));
}

pub fn shortcut(view: Id) -> (u32, u32) {
    let field = state::<ShortcutField>(view);
    (field.key_code.get(), field.modifiers.get())
}

fn window_of(view: Id) -> Id {
    unsafe { msg![view, window] }
}

fn is_first_responder(view: Id) -> bool {
    let window = window_of(view);
    if window.is_null() {
        return false;
    }
    let first: Id = unsafe { msg![window, firstResponder] };
    first == view
}

unsafe extern "C" fn draw(view: Id, _: Sel, _: CGRect) {
    let field = state::<ShortcutField>(view);
    let recording = field.recording.get();
    let b = bounds(view);
    let path = rounded_path(b.inset(0.5, 0.5), 7.0);
    set_fill(if recording { with_alpha(accent_color(), 0.14) } else { with_alpha(label_color(), 0.08) });
    unsafe { call![path, fill] };
    if recording {
        set_stroke(accent_color());
        unsafe {
            call![path, setLineWidth: 1.0f64];
            call![path, stroke];
        }
    }
    let live = field.live.get();
    let text = if recording {
        if live != 0 { modifier_names(live) } else { String::from("Type shortcut") }
    } else {
        shortcut_name(field.key_code.get(), field.modifiers.get())
    };
    let style = text_style(
        13.0,
        if recording { weight_regular() } else { weight_medium() },
        if recording { secondary_label_color() } else { label_color() },
    );
    let text = ns(&text);
    let size = text_size(text.id(), style.id());
    draw_at(text.id(), point(round(b.mid_x() - size.width / 2.0), round(b.mid_y() - size.height / 2.0)), style.id());
}

unsafe extern "C" fn mouse_down(view: Id, _: Sel, _: Id) {
    if state::<ShortcutField>(view).recording.get() {
        stop_recording(view);
    } else {
        start_recording(view);
    }
}

fn start_recording(view: Id) {
    let window = window_of(view);
    if !window.is_null() {
        let _: bool = unsafe { msg![window, makeFirstResponder: view] };
    }
    let field = state::<ShortcutField>(view);
    field.recording.set(true);
    field.live.set(0);
    unregister(); // so pressing the current shortcut records it instead of closing Pounce
    set_needs_display(view);
}

fn stop_recording(view: Id) {
    let field = state::<ShortcutField>(view);
    if !field.recording.get() {
        return;
    }
    field.recording.set(false);
    field.live.set(0);
    register(field.key_code.get(), field.modifiers.get());
    set_needs_display(view);
    changed(view);
    hand_back(view);
}

/// The page around the field shows whether the shortcut works.
fn changed(view: Id) {
    let page: Id = unsafe { msg![view, superview] };
    if !page.is_null() {
        crate::settings::refresh(page);
    }
}

fn hand_back(view: Id) {
    if !is_first_responder(view) {
        return;
    }
    let responder = state::<ShortcutField>(view).return_responder.borrow().as_ref().and_then(|w| w.load());
    let window = window_of(view);
    let _: bool = unsafe { msg![window, makeFirstResponder: responder.as_ref().map_or(NIL, |r| r.id())] };
}

unsafe extern "C" fn resign_first_responder(view: Id, _: Sel) -> bool {
    stop_recording(view);
    true
}

unsafe extern "C" fn flags_changed(view: Id, _: Sel, event: Id) {
    let field = state::<ShortcutField>(view);
    if !field.recording.get() {
        let () = msg_super!(view, cls!(NSView), flagsChanged: event);
        return;
    }
    let flags: usize = unsafe { msg![event, modifierFlags] };
    field.live.set(carbon_modifiers(flags));
    set_needs_display(view);
}

unsafe extern "C" fn perform_key_equivalent(view: Id, _: Sel, event: Id) -> bool {
    if !state::<ShortcutField>(view).recording.get() || !is_first_responder(view) {
        return msg_super!(view, cls!(NSView), performKeyEquivalent: event);
    }
    record(view, event);
    true
}

unsafe extern "C" fn key_down(view: Id, _: Sel, event: Id) {
    if !state::<ShortcutField>(view).recording.get() {
        let () = msg_super!(view, cls!(NSView), keyDown: event);
        return;
    }
    record(view, event);
}

fn record(view: Id, event: Id) {
    let field = state::<ShortcutField>(view);
    let (flags, key): (usize, u16) = unsafe { (msg![event, modifierFlags], msg![event, keyCode]) };
    let modifiers = carbon_modifiers(flags);
    let key_code = key as u32;
    if modifiers == 0 && (key == KVK_ESCAPE || key == KVK_DELETE) {
        stop_recording(view);
        return;
    }
    if !allowed(key_code, modifiers) {
        unsafe { NSBeep() };
        return;
    }
    if !register(key_code, modifiers) {
        unsafe { NSBeep() };
        stop_recording(view);
        return;
    }
    field.recording.set(false);
    field.live.set(0);
    field.key_code.set(key_code);
    field.modifiers.set(modifiers);
    defaults::set_integer(Key::HotKeyCode, key_code as isize);
    defaults::set_integer(Key::HotKeyModifiers, modifiers as isize);
    set_needs_display(view);
    changed(view);
    hand_back(view);
}

// VoiceOver: a button that starts recording.

unsafe extern "C" fn accessibility_role(_: Id, _: Sel) -> Id {
    unsafe { NSAccessibilityButtonRole }
}

unsafe extern "C" fn accessibility_label(_: Id, _: Sel) -> Id {
    nsstr!("Shortcut to open Pounce")
}

unsafe extern "C" fn accessibility_value(view: Id, _: Sel) -> Id {
    let field = state::<ShortcutField>(view);
    if field.recording.get() {
        return nsstr!("Type shortcut");
    }
    ns(&shortcut_name(field.key_code.get(), field.modifiers.get())).autorelease()
}

unsafe extern "C" fn accessibility_press(view: Id, _: Sel) -> bool {
    if !state::<ShortcutField>(view).recording.get() {
        start_recording(view);
    }
    true
}
