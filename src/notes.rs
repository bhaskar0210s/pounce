//! Notes from Apple's Notes app. Their titles are read from Notes' database, which macOS opens only
//! to apps with Full Disk Access, for choosing notes in Settings; a note opens with its applenotes:
//! link, which needs no permission.

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr;

use crate::os;
use crate::text::is_space;

/// A note as Pounce keeps it: Notes' identifier for it and its title (the note's first line).
#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotesError {
    NoAccess,   // macOS keeps the database from Pounce: it needs Full Disk Access
    Missing,    // there is no Notes database: Notes was never used on this Mac
    Unreadable, // the database isn't laid out as Pounce expects (a later Notes changed it)
}

/// The link that opens a note in Notes, or None when `id` isn't a note identifier (a UUID).
pub fn note_link(id: &str) -> Option<String> {
    // 8-4-4-4-12 hexadecimal digits.
    let mut count = 0;
    for &byte in id.as_bytes() {
        let dash = count == 8 || count == 13 || count == 18 || count == 23;
        let hex = byte.is_ascii_digit() || (byte | 0x20 >= b'a' && byte | 0x20 <= b'f');
        if if dash { byte != b'-' } else { !hex } {
            return None;
        }
        count += 1;
    }
    if count != 36 {
        return None;
    }
    let mut link = String::from("applenotes:note/");
    link.push_str(id);
    Some(link)
}

/// A title as Pounce shows it: no spaces around it, and no stand-ins for attachments (U+FFFC).
pub fn note_title(text: &str) -> String {
    let kept: String = text.chars().filter(|&c| c != '\u{FFFC}').collect();
    String::from(kept.trim_matches(|c: char| is_space(c as u32)))
}

// SQLite, from the system's libsqlite3.
#[link(name = "sqlite3")]
unsafe extern "C" {
    pub(crate) fn sqlite3_open_v2(path: *const c_char, db: *mut *mut c_void, flags: c_int, vfs: *const c_char) -> c_int;
    pub(crate) fn sqlite3_close(db: *mut c_void) -> c_int;
    pub(crate) fn sqlite3_busy_timeout(db: *mut c_void, ms: c_int) -> c_int;
    pub(crate) fn sqlite3_exec(
        db: *mut c_void,
        sql: *const c_char,
        callback: *const c_void,
        argument: *mut c_void,
        error: *mut *mut c_char,
    ) -> c_int;
    pub(crate) fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        length: c_int,
        statement: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    pub(crate) fn sqlite3_step(statement: *mut c_void) -> c_int;
    pub(crate) fn sqlite3_column_text(statement: *mut c_void, column: c_int) -> *const c_char;
    pub(crate) fn sqlite3_finalize(statement: *mut c_void) -> c_int;
}

pub(crate) const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
pub(crate) const SQLITE_OPEN_READONLY: c_int = 0x1;
#[cfg(test)]
pub(crate) const SQLITE_OPEN_READWRITE: c_int = 0x2;
#[cfg(test)]
pub(crate) const SQLITE_OPEN_CREATE: c_int = 0x4;

/// Closes a database when dropped.
struct Database(*mut c_void);

impl Drop for Database {
    fn drop(&mut self) {
        unsafe { sqlite3_close(self.0) };
    }
}

/// Finalizes a statement when dropped.
struct Statement(*mut c_void);

impl Drop for Statement {
    fn drop(&mut self) {
        unsafe { sqlite3_finalize(self.0) };
    }
}

const QUERY: &CStr = c"SELECT n.ZIDENTIFIER, n.ZTITLE1 FROM ZICCLOUDSYNCINGOBJECT AS n
    JOIN ZICCLOUDSYNCINGOBJECT AS f ON f.Z_PK = n.ZFOLDER
    WHERE n.Z_ENT = (SELECT Z_ENT FROM Z_PRIMARYKEY WHERE Z_NAME = 'ICNote')
      AND IFNULL(n.ZMARKEDFORDELETION, 0) = 0 AND IFNULL(f.ZMARKEDFORDELETION, 0) = 0
      AND IFNULL(f.ZFOLDERTYPE, 0) <> 1
    ORDER BY n.ZMODIFICATIONDATE1 DESC";

/// The notes in Notes, the most recently changed first: the ones Notes lists, so not those deleted
/// or in Recently Deleted, and not the empty stand-ins its database also holds.
pub fn read_notes(path: &str) -> Result<Vec<Note>, NotesError> {
    let c_path = os::c_path(path);
    unsafe {
        // macOS answers an app without access with EPERM: tell that apart from a missing file
        // before SQLite hides it.
        let file = os::open(c_path.as_ptr().cast(), os::O_RDONLY);
        if file < 0 {
            return Err(match os::errno() {
                os::ENOENT => NotesError::Missing,
                os::EPERM | os::EACCES => NotesError::NoAccess,
                _ => NotesError::Unreadable,
            });
        }
        os::close(file);

        let mut handle = ptr::null_mut();
        let opened = sqlite3_open_v2(c_path.as_ptr().cast(), &mut handle, SQLITE_OPEN_READONLY, ptr::null());
        let database = Database(handle);
        if opened != SQLITE_OK || handle.is_null() {
            return Err(NotesError::Unreadable);
        }
        sqlite3_busy_timeout(database.0, 500); // Notes may be saving a note
        sqlite3_exec(database.0, c"PRAGMA cache_size = -256".as_ptr(), ptr::null(), ptr::null_mut(), ptr::null_mut());

        let mut handle = ptr::null_mut();
        let prepared = sqlite3_prepare_v2(database.0, QUERY.as_ptr(), -1, &mut handle, ptr::null_mut());
        let statement = Statement(handle);
        if prepared != SQLITE_OK || handle.is_null() {
            return Err(NotesError::Unreadable);
        }

        let mut notes = Vec::new();
        let mut seen = BTreeSet::new();
        loop {
            let step = sqlite3_step(statement.0);
            if step == SQLITE_DONE {
                break;
            }
            if step != SQLITE_ROW {
                return Err(NotesError::Unreadable);
            }
            let id = sqlite3_column_text(statement.0, 0);
            let title = sqlite3_column_text(statement.0, 1);
            if id.is_null() || title.is_null() {
                continue;
            }
            let id = String::from_utf8_lossy(CStr::from_ptr(id).to_bytes()).into_owned();
            let title = note_title(&String::from_utf8_lossy(CStr::from_ptr(title).to_bytes()));
            if note_link(&id).is_some() && !title.is_empty() && !seen.contains(&id) {
                seen.insert(id.clone());
                notes.push(Note { id, title });
            }
        }
        Ok(notes)
    }
}
