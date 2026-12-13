//! Pounce's settings in the user defaults (app.pounce.Pounce).

use alloc::string::String;
use alloc::vec::Vec;

use crate::sys::objc::*;

#[derive(Clone, Copy)]
pub enum Key {
    Apps,
    Recents, // the apps, notes and pages chosen, most recent first
    Notes,   // the notes added from Notes: [["id": …, "title": …]]
    Panes,   // the pages of System Settings added: [identifier]
    HotKeyCode,
    HotKeyModifiers,
    LaunchedBefore,
    LaunchAtLogin,
}

fn name(key: Key) -> Id {
    match key {
        Key::Apps => nsstr!("apps"),
        Key::Recents => nsstr!("recents"),
        Key::Notes => nsstr!("notes"),
        Key::Panes => nsstr!("panes"),
        Key::HotKeyCode => nsstr!("hotKeyCode"),
        Key::HotKeyModifiers => nsstr!("hotKeyModifiers"),
        Key::LaunchedBefore => nsstr!("launchedBefore"),
        Key::LaunchAtLogin => nsstr!("launchAtLogin"),
    }
}

fn defaults() -> Id {
    unsafe { msg![cls!(NSUserDefaults), standardUserDefaults] }
}

/// Launch at login is on until it is turned off in Settings.
pub fn register() {
    unsafe {
        let yes: Id = msg![cls!(NSNumber), numberWithBool: true];
        let keys = [name(Key::LaunchAtLogin)];
        let values = [yes];
        let dict: Id = msg![cls!(NSDictionary), dictionaryWithObjects: values.as_ptr(), forKeys: keys.as_ptr(), count: 1usize];
        call![defaults(), registerDefaults: dict];
    }
}

/// Whether the setting has a value at all.
pub fn has(key: Key) -> bool {
    let value: Id = unsafe { msg![defaults(), objectForKey: name(key)] };
    !value.is_null()
}

pub fn integer(key: Key) -> isize {
    unsafe { msg![defaults(), integerForKey: name(key)] }
}

pub fn bool(key: Key) -> bool {
    unsafe { msg![defaults(), boolForKey: name(key)] }
}

pub fn set_integer(key: Key, value: isize) {
    unsafe { call![defaults(), setInteger: value, forKey: name(key)] }
}

pub fn set_bool(key: Key, value: bool) {
    unsafe { call![defaults(), setBool: value, forKey: name(key)] }
}

pub fn is_string(object: Id) -> bool {
    !object.is_null() && unsafe { msg![object, isKindOfClass: cls!(NSString)] }
}

/// The objects of an array setting (nothing when it isn't an array).
fn objects(key: Key) -> Vec<Id> {
    unsafe {
        let array: Id = msg![defaults(), arrayForKey: name(key)];
        if array.is_null() {
            return Vec::new();
        }
        let count: usize = msg![array, count];
        (0..count).map(|i| msg![array, objectAtIndex: i]).collect()
    }
}

/// The strings in an array setting; anything else in it is skipped.
pub fn strings(key: Key) -> Vec<String> {
    objects(key).into_iter().filter(|&o| is_string(o)).map(rust_string).collect()
}

/// An array setting of strings only: None when it holds anything else.
pub fn string_array(key: Key) -> Option<Vec<String>> {
    unsafe {
        let array: Id = msg![defaults(), stringArrayForKey: name(key)];
        if array.is_null() {
            return None;
        }
        let count: usize = msg![array, count];
        Some((0..count).map(|i| rust_string(msg![array, objectAtIndex: i])).collect())
    }
}

/// The dictionaries of strings in an array setting, as (id, title) when they have both.
pub fn notes() -> Vec<(Option<String>, Option<String>)> {
    let mut out = Vec::new();
    for item in objects(Key::Notes) {
        unsafe {
            let dictionary: bool = msg![item, isKindOfClass: cls!(NSDictionary)];
            if !dictionary {
                continue;
            }
            // Like a cast to [String: String]: every key and value must be a string.
            let keys: Id = msg![item, allKeys];
            let count: usize = msg![keys, count];
            let all_strings = (0..count).all(|i| {
                let key: Id = msg![keys, objectAtIndex: i];
                let value: Id = msg![item, objectForKey: key];
                is_string(key) && is_string(value)
            });
            if !all_strings {
                continue;
            }
            let id: Id = msg![item, objectForKey: nsstr!("id")];
            let title: Id = msg![item, objectForKey: nsstr!("title")];
            out.push(((!id.is_null()).then(|| rust_string(id)), (!title.is_null()).then(|| rust_string(title))));
        }
    }
    out
}

/// An NSArray of strings (autoreleased).
pub fn string_list<S: AsRef<str>>(items: &[S]) -> Id {
    let strings: Vec<Obj> = items.iter().map(|s| ns_string(s.as_ref())).collect();
    let ids: Vec<Id> = strings.iter().map(|s| s.id()).collect();
    unsafe { msg![cls!(NSArray), arrayWithObjects: ids.as_ptr(), count: ids.len()] }
}

pub fn set_strings<S: AsRef<str>>(key: Key, items: &[S]) {
    unsafe { call![defaults(), setObject: string_list(items), forKey: name(key)] }
}

/// Saves the added notes as [["id": …, "title": …]].
pub fn set_notes(notes: &[(&str, &str)]) {
    let mut keep = Vec::new();
    let mut items = Vec::new();
    for &(id, title) in notes {
        let (id, title) = (ns_string(id), ns_string(title));
        let keys = [nsstr!("id"), nsstr!("title")];
        let values = [id.id(), title.id()];
        let item: Id =
            unsafe { msg![cls!(NSDictionary), dictionaryWithObjects: values.as_ptr(), forKeys: keys.as_ptr(), count: 2usize] };
        items.push(item);
        keep.push((id, title));
    }
    unsafe {
        let array: Id = msg![cls!(NSArray), arrayWithObjects: items.as_ptr(), count: items.len()];
        call![defaults(), setObject: array, forKey: name(Key::Notes)];
    }
}
