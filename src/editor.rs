//! The text of the search line, the caret and the selection, with the editing and movement of the
//! standard macOS text keys. Positions count characters as people see them (grapheme clusters, as
//! Core Foundation finds them), so an emoji is one step.

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CFRange {
    location: isize,
    length: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFAllocatorNull: *const c_void;
    fn CFStringCreateWithCharactersNoCopy(
        allocator: *const c_void,
        characters: *const u16,
        length: isize,
        deallocator: *const c_void,
    ) -> *const c_void;
    fn CFStringGetRangeOfComposedCharactersAtIndex(string: *const c_void, index: isize) -> CFRange;
    fn CFCharacterSetGetPredefined(set: isize) -> *const c_void;
    fn CFCharacterSetIsLongCharacterMember(set: *const c_void, character: u32) -> bool;
    fn CFRelease(object: *const c_void);
}

const CF_CHARACTER_SET_LETTER: isize = 5; // L* and M*
const CF_CHARACTER_SET_ALPHANUMERIC: isize = 10; // L*, M* and N*

/// Where each character of `units` ends, in UTF-16 units.
fn character_ends(units: &[u16]) -> Vec<usize> {
    let mut ends = Vec::with_capacity(units.len());
    if units.is_empty() {
        return ends;
    }
    unsafe {
        let string = CFStringCreateWithCharactersNoCopy(
            core::ptr::null(),
            units.as_ptr(),
            units.len() as isize,
            kCFAllocatorNull,
        );
        let mut i = 0;
        while i < units.len() {
            let end = if string.is_null() {
                i + 1
            } else {
                let range = CFStringGetRangeOfComposedCharactersAtIndex(string, i as isize);
                ((range.location + range.length).max(0) as usize).clamp(i + 1, units.len())
            };
            ends.push(end);
            i = end;
        }
        if !string.is_null() {
            CFRelease(string);
        }
    }
    ends
}

fn first_scalar(units: &[u16]) -> u32 {
    char::decode_utf16(units.iter().copied()).next().map_or(0xFFFD, |c| c.map_or(0xFFFD, |c| c as u32))
}

fn is_alphanumeric(c: u32) -> bool {
    unsafe { CFCharacterSetIsLongCharacterMember(CFCharacterSetGetPredefined(CF_CHARACTER_SET_ALPHANUMERIC), c) }
}

fn is_number(c: u32) -> bool {
    is_alphanumeric(c) && !unsafe { CFCharacterSetIsLongCharacterMember(CFCharacterSetGetPredefined(CF_CHARACTER_SET_LETTER), c) }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct LineEditor {
    units: Vec<u16>, // the text in UTF-16
    ends: Vec<usize>, // where each character ends in `units`
    caret: usize,    // 0...count
    anchor: usize,   // the other end of the selection: equal to the caret when nothing is selected
}

impl LineEditor {
    pub fn new(text: &str) -> LineEditor {
        let units: Vec<u16> = text.encode_utf16().collect();
        let ends = character_ends(&units);
        let count = ends.len();
        LineEditor { units, ends, caret: count, anchor: count }
    }

    pub fn text(&self) -> String {
        String::from_utf16_lossy(&self.units)
    }

    /// The text in UTF-16, for Core Text and input methods.
    pub fn units(&self) -> &[u16] {
        &self.units
    }

    pub fn count(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn anchor(&self) -> usize {
        self.anchor
    }

    /// The selection as (lower, upper) character positions.
    pub fn selection(&self) -> (usize, usize) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.caret
    }

    pub fn selected_text(&self) -> String {
        let (lower, upper) = self.selection();
        String::from_utf16_lossy(&self.units[self.utf16_offset(lower as isize)..self.utf16_offset(upper as isize)])
    }

    /// Whether the text (not just the caret or selection) differs from `other`'s.
    pub fn same_text(&self, other: &LineEditor) -> bool {
        self.units == other.units && self.ends == other.ends
    }

    fn start(&self, i: usize) -> usize {
        if i == 0 { 0 } else { self.ends[i - 1] }
    }

    fn clamp(&self, position: isize) -> usize {
        position.clamp(0, self.count() as isize) as usize
    }

    // Editing

    pub fn clear(&mut self) {
        *self = LineEditor::default();
    }

    /// Typing and pasting: the text replaces the selection, and the caret goes after it.
    pub fn insert(&mut self, text: &str) {
        let (lower, upper) = self.selection();
        self.replace(lower as isize, upper as isize, text);
    }

    /// Replaces a range (clamped to the text) and puts the caret after the new text. The new text
    /// is split into characters on its own, as it is typed or pasted.
    pub fn replace(&mut self, lower: isize, upper: isize, text: &str) {
        let lower = self.clamp(lower);
        let upper = (upper.max(lower as isize) as usize).min(self.count());
        let inserted: Vec<u16> = text.encode_utf16().collect();
        let inserted_ends = character_ends(&inserted);
        let (from, to) = (self.start(lower), self.start(upper));
        let delta = inserted.len() as isize - (to - from) as isize;
        self.units.splice(from..to, inserted);
        let shifted: Vec<usize> = self.ends[upper..].iter().map(|&e| (e as isize + delta) as usize).collect();
        self.ends.truncate(lower);
        self.ends.extend(inserted_ends.iter().map(|&e| e + from));
        let added = inserted_ends.len();
        self.ends.extend(shifted);
        self.caret = lower + added;
        self.anchor = self.caret;
    }

    /// ⌫: the selection, or the character before the caret.
    pub fn delete_backward(&mut self) {
        if self.has_selection() {
            return self.delete_selection();
        }
        if self.caret > 0 {
            self.replace(self.caret as isize - 1, self.caret as isize, "");
        }
    }

    /// ⌦, ⌃D: the selection, or the character after the caret.
    pub fn delete_forward(&mut self) {
        if self.has_selection() {
            return self.delete_selection();
        }
        if self.caret < self.count() {
            self.replace(self.caret as isize, self.caret as isize + 1, "");
        }
    }

    /// ⌥⌫: the selection, or back to the start of the word before the caret.
    pub fn delete_word_backward(&mut self) {
        if self.has_selection() {
            return self.delete_selection();
        }
        self.replace(self.word_start(self.caret as isize) as isize, self.caret as isize, "");
    }

    /// ⌥⌦: the selection, or on to the end of the word after the caret.
    pub fn delete_word_forward(&mut self) {
        if self.has_selection() {
            return self.delete_selection();
        }
        self.replace(self.caret as isize, self.word_end(self.caret as isize) as isize, "");
    }

    /// ⌘⌫: the selection, or everything before the caret.
    pub fn delete_to_start(&mut self) {
        if self.has_selection() {
            return self.delete_selection();
        }
        self.replace(0, self.caret as isize, "");
    }

    /// ⌃K: the selection, or everything after the caret.
    pub fn delete_to_end(&mut self) {
        if self.has_selection() {
            return self.delete_selection();
        }
        self.replace(self.caret as isize, self.count() as isize, "");
    }

    fn delete_selection(&mut self) {
        let (lower, upper) = self.selection();
        self.replace(lower as isize, upper as isize, "");
    }

    // Moving

    /// Puts the caret at `position`; `extending` keeps the other end of the selection where it is.
    pub fn move_to(&mut self, position: isize, extending: bool) {
        self.caret = self.clamp(position);
        if !extending {
            self.anchor = self.caret;
        }
    }

    /// ← and ⌃B. Without ⇧, a selection collapses to its start.
    pub fn move_left(&mut self, extending: bool) {
        if self.has_selection() && !extending {
            return self.move_to(self.selection().0 as isize, false);
        }
        self.move_to(self.caret as isize - 1, extending);
    }

    /// → and ⌃F. Without ⇧, a selection collapses to its end.
    pub fn move_right(&mut self, extending: bool) {
        if self.has_selection() && !extending {
            return self.move_to(self.selection().1 as isize, false);
        }
        self.move_to(self.caret as isize + 1, extending);
    }

    /// ⌥←: to the start of this word or the one before.
    pub fn move_word_left(&mut self, extending: bool) {
        let from = if self.has_selection() && !extending { self.selection().0 } else { self.caret };
        self.move_to(self.word_start(from as isize) as isize, extending);
    }

    /// ⌥→: to the end of this word or the one after.
    pub fn move_word_right(&mut self, extending: bool) {
        let from = if self.has_selection() && !extending { self.selection().1 } else { self.caret };
        self.move_to(self.word_end(from as isize) as isize, extending);
    }

    /// ⌘←, ⌃A.
    pub fn move_to_start(&mut self, extending: bool) {
        self.move_to(0, extending);
    }

    /// ⌘→, ⌃E.
    pub fn move_to_end(&mut self, extending: bool) {
        self.move_to(self.count() as isize, extending);
    }

    /// ⌘A.
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.count();
    }

    /// Selects a range (clamped to the text), with the caret at its end.
    pub fn select(&mut self, lower: isize, upper: isize) {
        self.anchor = self.clamp(lower);
        self.caret = (upper.max(self.anchor as isize) as usize).min(self.count());
    }

    /// The word at a position, for a double-click: the word the position is in or right after, or
    /// the single character there when it isn't part of a word.
    pub fn word_at(&self, position: isize) -> (usize, usize) {
        let p = self.clamp(position);
        let count = self.count();
        let inside = if p < count && self.is_word(p) {
            Some(p)
        } else if p > 0 && self.is_word(p - 1) {
            Some(p - 1)
        } else {
            None
        };
        let Some(inside) = inside else { return (p, (p + 1).min(count)) };
        let (mut lower, mut upper) = (inside, inside + 1);
        while lower > 0 && self.is_word(lower - 1) {
            lower -= 1;
        }
        while upper < count && self.is_word(upper) {
            upper += 1;
        }
        (lower, upper)
    }

    // Words

    fn character(&self, i: usize) -> &[u16] {
        &self.units[self.start(i)..self.ends[i]]
    }

    fn is_single(&self, i: usize, c: u8) -> bool {
        self.character(i) == [c as u16]
    }

    fn is_number_at(&self, i: usize) -> bool {
        is_number(first_scalar(self.character(i)))
    }

    /// Letters, digits and _ make words; so does a point or comma between digits, so 12.5 is one
    /// word.
    fn is_word(&self, i: usize) -> bool {
        let c = first_scalar(self.character(i));
        if is_alphanumeric(c) || self.is_single(i, b'_') {
            return true;
        }
        (self.is_single(i, b'.') || self.is_single(i, b','))
            && i > 0
            && i + 1 < self.count()
            && self.is_number_at(i - 1)
            && self.is_number_at(i + 1)
    }

    pub fn word_start(&self, position: isize) -> usize {
        let mut i = self.clamp(position);
        while i > 0 && !self.is_word(i - 1) {
            i -= 1;
        }
        while i > 0 && self.is_word(i - 1) {
            i -= 1;
        }
        i
    }

    pub fn word_end(&self, position: isize) -> usize {
        let mut i = self.clamp(position);
        while i < self.count() && !self.is_word(i) {
            i += 1;
        }
        while i < self.count() && self.is_word(i) {
            i += 1;
        }
        i
    }

    // UTF-16, for Core Text and input methods

    pub fn utf16_offset(&self, position: isize) -> usize {
        self.start(self.clamp(position))
    }

    /// The character position at or after a UTF-16 offset.
    pub fn position(&self, utf16_offset: isize) -> usize {
        for i in 0..self.count() {
            if self.start(i) as isize >= utf16_offset {
                return i;
            }
        }
        self.count()
    }
}
