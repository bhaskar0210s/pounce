//! Test copy (built only by `make harness`): PounceTest reads commands from standard input and
//! answers on standard output. Its window never takes the keyboard and opens only on a Mac's
//! built-in display, so testing can't catch what someone types in other apps or cover the screens
//! they work on.
//!
//!   apps <path>|<path>…   the added apps          open | settings | close   show or hide the window
//!   type <text>           typing                  key <name> [cmd|shift|opt|ctrl…]   return, escape…
//!   state                 window, rows, selection snap <file.png>        a picture of the window
//!   appearance light|dark|system                  footprint              memory in use (bytes)
//!   bench <n>             open + type + close n times, with timings     wait <ms>   quit
//!   offscreen on|off      keep the window out of sight (long runs)
//!   click <row> [check|button]   a click on a row, its circle or its button
//!   notes <id>=<title>|…  the added notes          notesdb <path>         read notes from this database
//!   panes <id>|…          the added pages of System Settings
//!   recents | pasteboard  what was chosen, what was copied              press <title>   a button
//!   ax <n>                asks every view and row, n times, what VoiceOver asks

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_void};

use pounce::os::{getpid, uptime_seconds};

use crate::defaults::{self, Key};
use crate::draw::{ns, try_state};
use crate::list::{self, Kind, Part};
use crate::popup::built_in_screen;
use crate::settings::{self, FlatButton};
use crate::sys::appkit::*;
use crate::sys::cg::*;
use crate::sys::dispatch::{QOS_CLASS_USER_INITIATED, Queue};
use crate::sys::objc::*;
use crate::{app, field, harness_reply as reply, hotkey, popup};

#[link(name = "System")]
unsafe extern "C" {
    static mach_task_self_: u32;
    fn task_info(task: u32, flavor: i32, info: *mut u32, count: *mut u32) -> i32;
    fn posix_spawn(
        pid: *mut i32,
        path: *const c_char,
        actions: *const c_void,
        attributes: *const c_void,
        argv: *const *const c_char,
        envp: *const *const c_char,
    ) -> i32;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
    fn _NSGetEnviron() -> *const *const *const c_char;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSAppearanceNameAqua: Id;
    static NSAppearanceNameDarkAqua: Id;
}

const TASK_VM_INFO: i32 = 22;
const TASK_VM_INFO_COUNT: u32 = 93;
const PHYS_FOOTPRINT_OFFSET: usize = 144;

fn footprint() -> u64 {
    let mut info = [0u32; TASK_VM_INFO_COUNT as usize];
    let mut count = TASK_VM_INFO_COUNT;
    unsafe {
        if task_info(mach_task_self_, TASK_VM_INFO, info.as_mut_ptr(), &mut count) != 0 {
            return 0;
        }
        info.as_ptr().cast::<u8>().add(PHYS_FOOTPRINT_OFFSET).cast::<u64>().read_unaligned()
    }
}

fn key_code(name: &str) -> Option<u16> {
    Some(match name {
        "return" => KVK_RETURN,
        "enter" => KVK_ANSI_KEYPAD_ENTER,
        "escape" => KVK_ESCAPE,
        "up" => KVK_UP_ARROW,
        "down" => KVK_DOWN_ARROW,
        "pageup" => KVK_PAGE_UP,
        "pagedown" => KVK_PAGE_DOWN,
        "home" => KVK_HOME,
        "end" => KVK_END,
        "delete" => KVK_DELETE,
        "tab" => KVK_TAB,
        "space" => KVK_SPACE,
        "," => KVK_ANSI_COMMA,
        "q" => KVK_ANSI_Q,
        "w" => KVK_ANSI_W,
        "v" => KVK_ANSI_V,
        "c" => KVK_ANSI_C,
        "n" => KVK_ANSI_N,
        "p" => KVK_ANSI_P,
        "left" => KVK_LEFT_ARROW,
        "right" => KVK_RIGHT_ARROW,
        "fdelete" => KVK_FORWARD_DELETE,
        "a" => KVK_ANSI_A,
        "e" => KVK_ANSI_E,
        "b" => KVK_ANSI_B,
        "f" => KVK_ANSI_F,
        "k" => KVK_ANSI_K,
        "d" => KVK_ANSI_D,
        "h" => KVK_ANSI_H,
        "x" => KVK_ANSI_X,
        _ => return None,
    })
}

fn send(key: u16, characters: &str, flags: usize) {
    let Some(panel) = app().popup.panel_view() else { return };
    unsafe {
        let window: isize = msg![panel, windowNumber];
        let text = ns(characters);
        let info: Id = msg![cls!(NSProcessInfo), processInfo];
        let uptime: f64 = msg![info, systemUptime];
        let event: Id = msg![
            cls!(NSEvent),
            keyEventWithType: NS_EVENT_TYPE_KEY_DOWN,
            location: point(0.0, 0.0),
            modifierFlags: flags,
            timestamp: uptime,
            windowNumber: window,
            context: NIL,
            characters: text.id(),
            charactersIgnoringModifiers: text.id(),
            isARepeat: false,
            keyCode: key
        ];
        if event.is_null() {
            return;
        }
        // As AppKit routes it: key equivalents first, then the first responder.
        if flags & NS_EVENT_MODIFIER_FLAG_COMMAND != 0 {
            let handled: bool = msg![panel, performKeyEquivalent: event];
            if handled {
                return;
            }
        }
        let responder: Id = msg![panel, firstResponder];
        if !responder.is_null() {
            call![responder, keyDown: event];
        }
    }
}

/// The text as characters people see (emoji with skin tones, letters with accents…).
fn characters(text: &str) -> Vec<String> {
    let string = ns(text);
    let mut out = Vec::new();
    unsafe {
        let length: usize = msg![string, length];
        let mut at = 0usize;
        while at < length {
            let range: NSRange = msg![string, rangeOfComposedCharacterSequenceAtIndex: at];
            let part: Id = msg![string, substringWithRange: range];
            out.push(rust_string(part));
            at = range.location + range.length.max(1);
        }
    }
    out
}

fn last_path_component(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn state() -> String {
    let popup = &app().popup;
    let field_view = popup.field_view();
    let query = field_view.map(field::query).unwrap_or_default();
    let selected = popup.list_view().map_or(-1, list::selected);
    let mut lines = Vec::new();
    lines.push(format!("open={} settings={} query=[{}] selected={}", popup.is_open(), popup.settings_mode(), query, selected));
    if let Some(view) = field_view {
        let editor = field::editor(view);
        let (lower, upper) = editor.selection();
        lines.push(format!("caret={} selection={}..<{} [{}]", editor.caret(), lower, upper, editor.selected_text()));
    }
    if let (Some(panel), true) = (popup.panel_view(), popup.is_open()) {
        let (frame, key, number): (CGRect, bool, isize) = unsafe { (msg![panel, frame], msg![panel, isKeyWindow], msg![panel, windowNumber]) };
        lines.push(format!(
            "frame={},{},{}x{} key={} window={}",
            frame.min_x() as i64,
            frame.min_y() as i64,
            frame.size.width as i64,
            frame.size.height as i64,
            key,
            number
        ));
    }
    if let Some(list_view) = popup.list_view() {
        list::with_rows(list_view, |rows| {
            for (index, row) in rows.iter().enumerate() {
                let check = match row.checked {
                    Some(true) => " [x]",
                    Some(false) => " [ ]",
                    None => "",
                };
                let mut extras = String::new();
                if row.indented {
                    extras.push_str(" indented");
                }
                if let Some(accessory) = row.accessory {
                    extras.push_str(&format!(" {{{accessory}}}"));
                }
                if let Some(detail) = row.detail {
                    extras.push_str(&format!(" <{detail}>"));
                }
                if let Some(file) = &row.icon_file {
                    extras.push_str(&format!(" icon={}", last_path_component(file)));
                }
                match &row.kind {
                    Kind::Calc(_, shown) => lines.push(format!("  {index}: = {shown}")),
                    Kind::App(path) => lines.push(format!("  {index}: {}{check} ({path}) bold={:?}{extras}", row.name, row.bold)),
                    Kind::Note(id) => lines.push(format!("  {index}: {}{check} (note {id}) bold={:?}{extras}", row.name, row.bold)),
                    Kind::Pane(id) => lines.push(format!("  {index}: {}{check} (pane {id}) bold={:?}{extras}", row.name, row.bold)),
                }
            }
        });
        if list::count(list_view) == 0 {
            let empty = list::empty_text(list_view);
            if !empty.is_empty() {
                lines.push(format!("  (empty: {empty})"));
            }
        }
    }
    if let (true, Some(page)) = (popup.settings_mode(), popup.page_view()) {
        if settings::needs_full_disk_access(page) {
            lines.push(String::from("  notice: Full Disk Access"));
        }
    }
    lines.join("\n")
}

fn find_button(view: Id, title: &str) -> Option<Id> {
    if try_state::<FlatButton>(view).is_some() && settings::button_title(view) == title {
        return Some(view);
    }
    unsafe {
        let subviews: Id = msg![view, subviews];
        let count: usize = msg![subviews, count];
        for i in 0..count {
            if let Some(found) = find_button(msg![subviews, objectAtIndex: i], title) {
                return Some(found);
            }
        }
    }
    None
}

/// The view VoiceOver calls `label`, if it can be pressed.
fn find_labelled(view: Id, label: &str) -> Option<Id> {
    let pool = Pool::new();
    let pressable: bool = unsafe { msg![view, respondsToSelector: sel!("accessibilityPerformPress")] };
    let own: Id = unsafe { msg![view, accessibilityLabel] };
    let matches = pressable && !own.is_null() && rust_string(own) == label;
    drop(pool);
    if matches {
        return Some(view);
    }
    unsafe {
        let subviews: Id = msg![view, subviews];
        let count: usize = msg![subviews, count];
        for i in 0..count {
            if let Some(found) = find_labelled(msg![subviews, objectAtIndex: i], label) {
                return Some(found);
            }
        }
    }
    None
}

/// Asks a view, or an element of the list, what VoiceOver asks, and reads each answer, as VoiceOver
/// would after AppKit hands it over. An answer released once too often crashes here.
fn ask(object: Id, counts: &mut (usize, usize)) {
    let questions = [
        sel!("accessibilityRole"),
        sel!("accessibilitySubrole"),
        sel!("accessibilityRoleDescription"),
        sel!("accessibilityLabel"),
        sel!("accessibilityValue"),
        sel!("accessibilityTitle"),
        sel!("accessibilityHelp"),
        sel!("accessibilityPlaceholderValue"),
        sel!("accessibilitySelectedText"),
        sel!("accessibilitySelectedChildren"),
        sel!("accessibilityCustomActions"),
    ];
    for question in questions {
        let pool = Pool::new();
        let answers: bool = unsafe { msg![object, respondsToSelector: question] };
        if answers {
            let answer: Id = unsafe { ().send(object, question) };
            if !answer.is_null() {
                let _: Id = unsafe { msg![answer, description] };
            }
        }
        drop(pool);
    }
    let pool = Pool::new();
    let children: Id = unsafe { msg![object, accessibilityChildren] };
    if !children.is_null() {
        let count: usize = unsafe { msg![children, count] };
        for i in 0..count {
            let child: Id = unsafe { msg![children, objectAtIndex: i] };
            let is_view: bool = unsafe { msg![child, isKindOfClass: cls!(NSView)] };
            if !is_view {
                counts.1 += 1; // a row of the list: views are asked on their own
                ask(child, counts);
            }
        }
    }
    drop(pool);
}

fn ask_tree(view: Id, counts: &mut (usize, usize)) {
    counts.0 += 1;
    ask(view, counts);
    unsafe {
        let subviews: Id = msg![view, subviews];
        let count: usize = msg![subviews, count];
        for i in 0..count {
            ask_tree(msg![subviews, objectAtIndex: i], counts);
        }
    }
}

fn snap(window: isize, path: String) {
    let program = c"/usr/sbin/screencapture";
    let window = format!("-l{window}\0");
    let mut file = path;
    file.push('\0');
    let argv = [program.as_ptr(), c"-x".as_ptr(), c"-o".as_ptr(), window.as_ptr().cast(), file.as_ptr().cast(), core::ptr::null()];
    unsafe {
        let mut pid = 0;
        if posix_spawn(&mut pid, program.as_ptr(), core::ptr::null(), core::ptr::null(), argv.as_ptr(), *_NSGetEnviron()) == 0 {
            let mut status = 0;
            waitpid(pid, &mut status, 0);
        }
    }
}

fn median_max(values: &mut [f64]) -> String {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    format!("median {:.2} ms, max {:.2} ms", values[values.len() / 2], values.last().copied().unwrap_or(0.0))
}

fn display_ready() -> bool {
    if built_in_screen().is_some() {
        return true;
    }
    reply("error: no built-in display, not opening a window");
    false
}

fn run(line: &str) {
    let popup = &app().popup;
    let mut parts = line.splitn(2, ' ');
    let Some(command) = parts.next() else { return };
    let argument = parts.next().unwrap_or("");
    match command {
        "apps" => {
            let paths: Vec<&str> = argument.split('|').filter(|p| !p.is_empty()).collect();
            defaults::set_strings(Key::Apps, &paths);
            popup.catalog.borrow_mut().load();
            reply(&format!("ok {} apps", popup.catalog.borrow().apps.len()));
        }
        "open" | "settings" => {
            if !display_ready() {
                return;
            }
            if command == "open" {
                popup.show(false);
            } else {
                popup.show_settings();
            }
            reply("ok");
        }
        "close" => {
            popup.close();
            reply("ok");
        }
        "type" => {
            for character in characters(argument) {
                send(KVK_ANSI_A, &character, 0);
            }
            reply("ok");
        }
        "key" => {
            let mut words = argument.split(' ').filter(|w| !w.is_empty());
            let Some((name, code)) = words.next().and_then(|n| key_code(n).map(|c| (n, c))) else {
                reply("error: unknown key");
                return;
            };
            let mut flags = 0;
            for word in words {
                flags |= match word {
                    "cmd" => NS_EVENT_MODIFIER_FLAG_COMMAND,
                    "shift" => NS_EVENT_MODIFIER_FLAG_SHIFT,
                    "opt" => NS_EVENT_MODIFIER_FLAG_OPTION,
                    "ctrl" => NS_EVENT_MODIFIER_FLAG_CONTROL,
                    _ => 0,
                };
            }
            let characters = if name.chars().count() == 1 {
                name
            } else {
                match name {
                    "return" => "\r",
                    "escape" => "\u{1B}",
                    "tab" => "\t",
                    "space" => " ",
                    _ => "",
                }
            };
            send(code, characters, flags);
            reply("ok");
        }
        "state" => reply(&state()),
        "snap" => {
            let (Some(panel), true) = (popup.panel_view(), popup.is_open()) else {
                reply("error: not open");
                return;
            };
            // Let Core Animation put the newest drawing on screen first.
            let number: isize = unsafe { msg![panel, windowNumber] };
            let path = String::from(argument);
            Queue::main().run_after(0.4, move || {
                snap(number, path);
                reply("ok");
            });
        }
        "appearance" => {
            unsafe {
                let appearance: Id = match argument {
                    "dark" => msg![cls!(NSAppearance), appearanceNamed: NSAppearanceNameDarkAqua],
                    "light" => msg![cls!(NSAppearance), appearanceNamed: NSAppearanceNameAqua],
                    _ => NIL,
                };
                let application: Id = msg![cls!(NSApplication), sharedApplication];
                call![application, setAppearance: appearance];
            }
            reply("ok");
        }
        "press" => {
            // A button by its title, as VoiceOver presses it.
            let root: Id = match popup.panel_view() {
                Some(panel) => unsafe { msg![panel, contentView] },
                None => NIL,
            };
            if root.is_null() {
                reply("error: not pressable");
                return;
            }
            let Some(button) = find_button(root, argument) else {
                // Or another control, by what VoiceOver calls it (the shortcut field).
                if let Some(control) = find_labelled(root, argument) {
                    reply("pressed");
                    let _: bool = unsafe { msg![control, accessibilityPerformPress] };
                    return;
                }
                reply(&format!("error: no button {argument}"));
                return;
            };
            reply(if settings::button_is_enabled(button) { "pressed" } else { "disabled" });
            let _: bool = unsafe { msg![button, accessibilityPerformPress] };
        }
        "ax" => {
            let root: Id = match popup.panel_view() {
                Some(panel) => unsafe { msg![panel, contentView] },
                None => NIL,
            };
            if root.is_null() || !popup.is_open() {
                reply("error: not open");
                return;
            }
            let rounds = argument.parse::<usize>().unwrap_or(1).max(1);
            let mut counts = (0, 0);
            for _ in 0..rounds {
                counts = (0, 0);
                ask_tree(root, &mut counts);
            }
            reply(&format!("ok {} views {} rows", counts.0, counts.1));
        }
        "offscreen" => {
            popup.set_offscreen(argument != "off");
            reply("ok");
        }
        "footprint" => reply(&format!("{}", footprint())),
        "bench" => {
            if !display_ready() {
                return;
            }
            let rounds = argument.parse::<usize>().unwrap_or(20).max(1);
            let (mut opens, mut types, mut closes) = (Vec::new(), Vec::new(), Vec::new());
            for _ in 0..rounds {
                let mut start = uptime_seconds();
                popup.show(false);
                display_if_needed();
                opens.push((uptime_seconds() - start) * 1000.0);
                start = uptime_seconds();
                for character in ["c", "a"] {
                    send(KVK_ANSI_A, character, 0);
                }
                display_if_needed();
                types.push((uptime_seconds() - start) * 1000.0 / 2.0);
                start = uptime_seconds();
                popup.close();
                closes.push((uptime_seconds() - start) * 1000.0);
            }
            reply(&format!(
                "open: {}; per keystroke: {}; close: {}",
                median_max(&mut opens),
                median_max(&mut types),
                median_max(&mut closes)
            ));
        }
        "click" => {
            // a click on a row, as the pointer would make it
            let mut words = argument.split(' ').filter(|w| !w.is_empty());
            let row = words.next().and_then(|w| w.parse::<usize>().ok()).unwrap_or(0);
            let part = match words.next() {
                Some("check") => Part::Check,
                Some("button") => Part::Accessory,
                _ => Part::Row,
            };
            popup.list_did_click(row, part);
            reply("ok");
        }
        "notes" => {
            let pairs: Vec<(&str, &str)> = argument.split('|').filter(|i| !i.is_empty()).filter_map(|item| item.split_once('=')).collect();
            defaults::set_notes(&pairs);
            popup.catalog.borrow_mut().load();
            reply(&format!("ok {} notes", popup.catalog.borrow().notes.len()));
        }
        "notesdb" => {
            popup.set_notes_database(argument);
            reply("ok");
        }
        "panes" => {
            let ids: Vec<&str> = argument.split('|').filter(|p| !p.is_empty()).collect();
            defaults::set_strings(Key::Panes, &ids);
            popup.catalog.borrow_mut().load();
            reply(&format!("ok {} pages", popup.catalog.borrow().panes.len()));
        }
        "recents" => match defaults::string_array(Key::Recents) {
            Some(recents) => reply(&recents.join(" | ")),
            None => reply("(none)"),
        },
        "pasteboard" => unsafe {
            let text: Id = msg![popup.pasteboard(), stringForType: NSPasteboardTypeString];
            reply(&if text.is_null() { String::from("(empty)") } else { rust_string(text) });
        },
        "quit" => {
            popup.close();
            unsafe { call![popup.pasteboard(), releaseGlobally] };
            reply("ok");
            unsafe { pounce::os::exit(0) };
        }
        _ => reply(&format!("error: unknown command {command}")),
    }
}

fn display_if_needed() {
    if let Some(panel) = app().popup.panel_view() {
        unsafe { call![panel, displayIfNeeded] };
    }
}

/// Reads commands, one per line, until standard input closes.
fn read_commands() {
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = unsafe { pounce::os::read(0, chunk.as_mut_ptr().cast(), chunk.len()) };
        if read <= 0 {
            if read < 0 && pounce::os::errno() == pounce::os::EINTR {
                continue;
            }
            break;
        }
        buffer.extend_from_slice(&chunk[..read as usize]);
        while let Some(end) = buffer.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let text = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
            let command = text.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r');
            if command.is_empty() {
                continue;
            }
            if let Some(ms) = command.strip_prefix("wait ") {
                // pauses the commands that follow, not the app
                let ms = ms.trim().parse::<i64>().unwrap_or(0).clamp(0, 60_000) as u32;
                unsafe { pounce::os::usleep(ms * 1000) };
                continue;
            }
            let command = String::from(command);
            Queue::main().run(move || run(&command));
        }
    }
    // The pipe closed: give the test clipboard back, as `quit` does.
    Queue::main().run(|| unsafe {
        call![app().popup.pasteboard(), releaseGlobally];
        pounce::os::exit(0)
    });
}

pub fn start() {
    let popup = &app().popup;
    popup::set_takes_keyboard(false);
    popup.set_built_in_only(true);
    // Never a real app: Return and clicks only report what they would open.
    popup.set_opens_nothing(true);
    // Never the real clipboard: tests copy results and paste text.
    let name = ns(&format!("app.pounce.test.{}", unsafe { getpid() }));
    let board: Id = unsafe { msg![cls!(NSPasteboard), pasteboardWithName: name.id()] };
    if let Some(board) = unsafe { Obj::from_borrowed(board) } {
        popup.set_pasteboard(board);
    }
    hotkey::set_testing(); // the test copy never registers the real shortcut
    // Never the real notes (a test started from a terminal with Full Disk Access could read them):
    // `notesdb` points it at a test database.
    popup.set_notes_database("/nonexistent/NoteStore.sqlite");
    Queue::global(QOS_CLASS_USER_INITIATED).run(read_commands);
    reply("ready");
}
