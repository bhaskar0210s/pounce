//! The search line at the top of the window: text with a caret and a selection, edited with the
//! standard macOS keys (arrows, ⌥ for words, ⌘ and ⌃A/⌃E for the ends, ⇧ to select). Pounce reads
//! the keyboard here itself (with input method support) instead of using a system text field: those
//! bring the whole text system along, plus an AutoFill helper process.

use alloc::string::String;
use core::cell::{Cell, OnceCell, RefCell};
use core::ffi::c_void;
use core::ptr;

use pounce::editor::LineEditor;
use pounce::os::round;

use crate::draw::*;
use crate::sys::appkit::*;
use crate::sys::cg::*;
use crate::sys::frameworks::*;
use crate::sys::objc::*;
use crate::{MainThread, app};

const NOT_FOUND: usize = NS_NOT_FOUND as usize;
const TEXT_X: f64 = 48.0; // where the text starts, after the magnifying glass

pub fn field_font() -> Id {
    unsafe { msg![cls!(NSFont), systemFontOfSize: 20.0f64] }
}

pub struct SearchField {
    editor: RefCell<LineEditor>,
    marked: RefCell<String>, // an input method's composition, shown at the caret, not part of the text yet
    caret_x: Cell<f64>,      // where the caret was drawn, for input method windows
    scroll_x: Cell<f64>,     // how far long text is scrolled to keep the caret in view
    line: RefCell<Option<CFRef<c_void>>>, // the text as last drawn, for clicks
    shown_width: Cell<f64>,  // the width of the text as last drawn
    placeholder: Cell<&'static str>,
    badge: Cell<&'static str>, // a word at the right end, such as "Settings"
}

static CLASS: MainThread<OnceCell<ViewClass>> = MainThread(OnceCell::new());

impl ViewState for SearchField {
    fn class() -> &'static ViewClass {
        CLASS.0.get_or_init(|| unsafe {
            let mut d = canvas_class::<SearchField>(c"PNSearchField");
            d.protocol(c"NSTextInputClient");
            d.protocol(c"NSTextInputTraits");
            d.method(sel!("acceptsFirstResponder"), return_yes as *const c_void, c"B@:");
            d.method(sel!("inputContext"), input_context as *const c_void, c"@@:");
            d.method(sel!("keyDown:"), key_down as *const c_void, c"v@:@");
            d.method(sel!("doCommandBySelector:"), do_command as *const c_void, c"v@::");
            d.method(sel!("mouseDown:"), mouse_down as *const c_void, c"v@:@");
            d.method(sel!("mouseDragged:"), mouse_dragged as *const c_void, c"v@:@");
            d.method(sel!("resetCursorRects"), reset_cursor_rects as *const c_void, c"v@:");
            d.method(sel!("insertText:replacementRange:"), insert_text as *const c_void, c"v@:@{_NSRange=QQ}");
            d.method(
                sel!("setMarkedText:selectedRange:replacementRange:"),
                set_marked_text as *const c_void,
                c"v@:@{_NSRange=QQ}{_NSRange=QQ}",
            );
            d.method(sel!("unmarkText"), unmark_text as *const c_void, c"v@:");
            d.method(sel!("selectedRange"), selected_range as *const c_void, c"{_NSRange=QQ}@:");
            d.method(sel!("markedRange"), marked_range as *const c_void, c"{_NSRange=QQ}@:");
            d.method(sel!("hasMarkedText"), has_marked_text as *const c_void, c"B@:");
            d.method(
                sel!("attributedSubstringForProposedRange:actualRange:"),
                attributed_substring as *const c_void,
                c"@@:{_NSRange=QQ}^{_NSRange=QQ}",
            );
            d.method(sel!("validAttributesForMarkedText"), valid_attributes as *const c_void, c"@@:");
            d.method(
                sel!("firstRectForCharacterRange:actualRange:"),
                first_rect as *const c_void,
                c"{CGRect={CGPoint=dd}{CGSize=dd}}@:{_NSRange=QQ}^{_NSRange=QQ}",
            );
            d.method(sel!("characterIndexForPoint:"), character_index as *const c_void, c"Q@:{CGPoint=dd}");
            d.method(sel!("drawRect:"), draw as *const c_void, c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}");
            d.method(sel!("isAccessibilityElement"), return_yes as *const c_void, c"B@:");
            d.method(sel!("accessibilityRole"), accessibility_role as *const c_void, c"@@:");
            d.method(sel!("accessibilitySubrole"), accessibility_subrole as *const c_void, c"@@:");
            d.method(sel!("accessibilityLabel"), accessibility_label as *const c_void, c"@@:");
            d.method(sel!("accessibilityValue"), accessibility_value as *const c_void, c"@@:");
            d.method(sel!("accessibilityNumberOfCharacters"), accessibility_count as *const c_void, c"q@:");
            d.method(sel!("accessibilitySelectedTextRange"), selected_range as *const c_void, c"{_NSRange=QQ}@:");
            d.method(sel!("accessibilitySelectedText"), accessibility_selected_text as *const c_void, c"@@:");
            // A search box wants none of the system's text services.
            for (getter, setter) in [
                (sel!("autocorrectionType"), sel!("setAutocorrectionType:")),
                (sel!("spellCheckingType"), sel!("setSpellCheckingType:")),
                (sel!("grammarCheckingType"), sel!("setGrammarCheckingType:")),
                (sel!("smartQuotesType"), sel!("setSmartQuotesType:")),
                (sel!("smartDashesType"), sel!("setSmartDashesType:")),
                (sel!("smartInsertDeleteType"), sel!("setSmartInsertDeleteType:")),
                (sel!("textReplacementType"), sel!("setTextReplacementType:")),
                (sel!("dataDetectionType"), sel!("setDataDetectionType:")),
                (sel!("linkDetectionType"), sel!("setLinkDetectionType:")),
                (sel!("textCompletionType"), sel!("setTextCompletionType:")),
                (sel!("inlinePredictionType"), sel!("setInlinePredictionType:")),
                (sel!("mathExpressionCompletionType"), sel!("setMathExpressionCompletionType:")),
            ] {
                d.method(getter, trait_no as *const c_void, c"q@:");
                d.method(setter, trait_set as *const c_void, c"v@:q");
            }
            d.method(sel!("writingToolsBehavior"), writing_tools_none as *const c_void, c"q@:");
            d.method(sel!("setWritingToolsBehavior:"), trait_set as *const c_void, c"v@:q");
            register_view(d, cls!(NSView))
        })
    }
}

/// A new search line (+1).
pub fn new() -> Obj {
    let state = SearchField {
        editor: RefCell::new(LineEditor::default()),
        marked: RefCell::new(String::new()),
        caret_x: Cell::new(0.0),
        scroll_x: Cell::new(0.0),
        line: RefCell::new(None),
        shown_width: Cell::new(0.0),
        placeholder: Cell::new("Search"),
        badge: Cell::new(""),
    };
    new_canvas(ZERO_RECT, state)
}

fn field(view: Id) -> &'static SearchField {
    state::<SearchField>(view)
}

pub fn query(view: Id) -> String {
    field(view).editor.borrow().text()
}

/// The editor's state, for the test copy.
pub fn editor(view: Id) -> LineEditor {
    field(view).editor.borrow().clone()
}

pub fn set_placeholder(view: Id, placeholder: &'static str) {
    if field(view).placeholder.replace(placeholder) != placeholder {
        set_needs_display(view);
    }
}

pub fn set_badge(view: Id, badge: &'static str) {
    if field(view).badge.replace(badge) != badge {
        set_needs_display(view);
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// One line: line breaks and tabs become spaces.
fn single_line(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\u{0B}' | '\u{0C}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' | '\t' => ' ',
            c => c,
        })
        .collect()
}

/// The text of an NSString or NSAttributedString.
fn text_of(string: Id) -> String {
    unsafe {
        if string.is_null() {
            return String::new();
        }
        let attributed: bool = msg![string, isKindOfClass: cls!(NSAttributedString)];
        if attributed {
            return rust_string(msg![string, string]);
        }
        let plain: bool = msg![string, isKindOfClass: cls!(NSString)];
        if plain { rust_string(string) } else { String::new() }
    }
}

fn discard_marked_text(view: Id) {
    unsafe {
        let context: Id = msg![view, inputContext];
        if !context.is_null() {
            call![context, discardMarkedText];
        }
    }
}

pub fn clear(view: Id) {
    let field = field(view);
    field.editor.borrow_mut().clear();
    field.marked.borrow_mut().clear();
    field.scroll_x.set(0.0);
    discard_marked_text(view);
    set_needs_display(view);
}

/// The text changed: the results follow.
fn edited(view: Id) {
    set_needs_display(view);
    app().popup.query_changed();
}

/// Only the caret or the selection moved.
fn moved(view: Id) {
    set_needs_display(view);
    unsafe { NSAccessibilityPostNotification(view, NSAccessibilitySelectedTextChangedNotification) };
}

// Clipboard

pub fn paste(view: Id) {
    let field = field(view);
    unsafe {
        let board = app().popup.pasteboard();
        let string: Id = msg![board, stringForType: NSPasteboardTypeString];
        if string.is_null() {
            return;
        }
        let length: usize = msg![string, length];
        if length == 0 {
            return;
        }
        let mut string = string;
        if length > 500 {
            let range: NSRange = msg![string, rangeOfComposedCharacterSequenceAtIndex: 500usize];
            string = msg![string, substringToIndex: range.location];
        }
        if !field.marked.borrow().is_empty() {
            // an input method's unfinished text gives way to what is pasted
            discard_marked_text(view);
            field.marked.borrow_mut().clear();
        }
        field.editor.borrow_mut().insert(&single_line(&rust_string(string)));
    }
    edited(view);
}

/// ⌘C and ⌘X: the selected text. False when nothing is selected.
pub fn copy_selection(view: Id, cut: bool) -> bool {
    let field = field(view);
    if !field.editor.borrow().has_selection() || !field.marked.borrow().is_empty() {
        return false;
    }
    let text = field.editor.borrow().selected_text();
    app().popup.copy(&text);
    if cut {
        field.editor.borrow_mut().delete_backward();
        edited(view);
    }
    true
}

pub fn select_all_text(view: Id) {
    let field = field(view);
    if !field.marked.borrow().is_empty() {
        return;
    }
    field.editor.borrow_mut().select_all();
    moved(view);
}

// Keys

fn using_input_method() -> bool {
    unsafe {
        let source = CFRef::adopt(TISCopyCurrentKeyboardInputSource());
        if source.is_null() {
            return false;
        }
        let kind = TISGetInputSourceProperty(source.get(), kTISPropertyInputSourceType);
        if kind.is_null() {
            return false;
        }
        [kTISTypeKeyboardInputMode, kTISTypeKeyboardInputMethodModeEnabled, kTISTypeKeyboardInputMethodWithoutModes]
            .iter()
            .any(|&t| CFEqual(t.cast(), kind))
    }
}

// With an ordinary keyboard layout Pounce reads keys itself and has no input context: a text input
// context makes macOS start an AutoFill helper process (about 13 MB). Input methods (Chinese,
// Japanese, Korean…) need one to compose text, so it exists only while one of them is the current
// input source.
unsafe extern "C" fn input_context(view: Id, _: Sel) -> Id {
    if using_input_method() { msg_super!(view, cls!(NSView), inputContext) } else { NIL }
}

unsafe extern "C" fn key_down(view: Id, _: Sel, event: Id) {
    unsafe {
        let context: Id = msg![view, inputContext];
        if !context.is_null() {
            let events: Id = msg![cls!(NSArray), arrayWithObject: event];
            call![view, interpretKeyEvents: events];
            return;
        }
        let flags: usize = msg![event, modifierFlags];
        let option = flags & NS_EVENT_MODIFIER_FLAG_OPTION != 0;
        let command = flags & NS_EVENT_MODIFIER_FLAG_COMMAND != 0;
        let control = flags & NS_EVENT_MODIFIER_FLAG_CONTROL != 0;
        let shift = flags & NS_EVENT_MODIFIER_FLAG_SHIFT != 0;
        let pick = |plain: Sel, extending: Sel| if shift { extending } else { plain };
        let key: u16 = msg![event, keyCode];
        let selector = match key {
            KVK_UP_ARROW => Some(sel!("moveUp:")),
            KVK_DOWN_ARROW => Some(sel!("moveDown:")),
            KVK_LEFT_ARROW => Some(if command {
                pick(sel!("moveToBeginningOfLine:"), sel!("moveToBeginningOfLineAndModifySelection:"))
            } else if option {
                pick(sel!("moveWordLeft:"), sel!("moveWordLeftAndModifySelection:"))
            } else {
                pick(sel!("moveLeft:"), sel!("moveLeftAndModifySelection:"))
            }),
            KVK_RIGHT_ARROW => Some(if command {
                pick(sel!("moveToEndOfLine:"), sel!("moveToEndOfLineAndModifySelection:"))
            } else if option {
                pick(sel!("moveWordRight:"), sel!("moveWordRightAndModifySelection:"))
            } else {
                pick(sel!("moveRight:"), sel!("moveRightAndModifySelection:"))
            }),
            KVK_PAGE_UP => Some(sel!("pageUp:")),
            KVK_PAGE_DOWN => Some(sel!("pageDown:")),
            KVK_HOME => Some(sel!("moveToBeginningOfDocument:")),
            KVK_END => Some(sel!("moveToEndOfDocument:")),
            KVK_RETURN | KVK_ANSI_KEYPAD_ENTER => Some(sel!("insertNewline:")),
            KVK_ESCAPE => Some(sel!("cancelOperation:")),
            KVK_TAB => Some(if shift { sel!("moveUp:") } else { sel!("moveDown:") }),
            KVK_DELETE => Some(if option {
                sel!("deleteWordBackward:")
            } else if command {
                sel!("deleteToBeginningOfLine:")
            } else {
                sel!("deleteBackward:")
            }),
            KVK_FORWARD_DELETE => Some(if option { sel!("deleteWordForward:") } else { sel!("deleteForward:") }),
            // The Emacs keys that every macOS text field understands.
            KVK_ANSI_A if control => {
                Some(pick(sel!("moveToBeginningOfParagraph:"), sel!("moveToBeginningOfParagraphAndModifySelection:")))
            }
            KVK_ANSI_E if control => Some(pick(sel!("moveToEndOfParagraph:"), sel!("moveToEndOfParagraphAndModifySelection:"))),
            KVK_ANSI_B if control => Some(pick(sel!("moveBackward:"), sel!("moveBackwardAndModifySelection:"))),
            KVK_ANSI_F if control => Some(pick(sel!("moveForward:"), sel!("moveForwardAndModifySelection:"))),
            KVK_ANSI_K if control => Some(sel!("deleteToEndOfParagraph:")),
            KVK_ANSI_D if control => Some(sel!("deleteForward:")),
            KVK_ANSI_H if control => Some(sel!("deleteBackward:")),
            KVK_ANSI_N if control => Some(sel!("moveDown:")),
            KVK_ANSI_P if control => Some(sel!("moveUp:")),
            _ => None,
        };
        if let Some(selector) = selector {
            do_command(view, sel!("doCommandBySelector:"), selector);
            return;
        }
        if command || control {
            return;
        }
        // Printable characters only (the keyboard layout has already applied dead keys such as
        // ⌥E E → é).
        let characters: Id = msg![event, characters];
        let text: String = rust_string(characters)
            .chars()
            .filter(|&c| {
                let v = c as u32;
                v >= 0x20 && v != 0x7F && !(0xF700..=0xF8FF).contains(&v)
            })
            .collect();
        if !text.is_empty() {
            insert(view, &text, None);
        }
    }
}

/// The standard text commands, from the keys above or from an input method; the rest go to the
/// window (↑ ↓, Return, Esc…).
unsafe extern "C" fn do_command(view: Id, _: Sel, selector: Sel) {
    let field = field(view);
    let before = field.editor.borrow().clone();
    {
        let mut editor = field.editor.borrow_mut();
        let is = |names: &[Sel]| names.contains(&selector);
        if is(&[sel!("moveLeft:"), sel!("moveBackward:")]) {
            editor.move_left(false);
        } else if is(&[sel!("moveRight:"), sel!("moveForward:")]) {
            editor.move_right(false);
        } else if is(&[sel!("moveLeftAndModifySelection:"), sel!("moveBackwardAndModifySelection:")]) {
            editor.move_left(true);
        } else if is(&[sel!("moveRightAndModifySelection:"), sel!("moveForwardAndModifySelection:")]) {
            editor.move_right(true);
        } else if is(&[sel!("moveWordLeft:"), sel!("moveWordBackward:")]) {
            editor.move_word_left(false);
        } else if is(&[sel!("moveWordRight:"), sel!("moveWordForward:")]) {
            editor.move_word_right(false);
        } else if is(&[sel!("moveWordLeftAndModifySelection:"), sel!("moveWordBackwardAndModifySelection:")]) {
            editor.move_word_left(true);
        } else if is(&[sel!("moveWordRightAndModifySelection:"), sel!("moveWordForwardAndModifySelection:")]) {
            editor.move_word_right(true);
        } else if is(&[sel!("moveToBeginningOfLine:"), sel!("moveToBeginningOfParagraph:"), sel!("moveToLeftEndOfLine:")]) {
            editor.move_to_start(false);
        } else if is(&[sel!("moveToEndOfLine:"), sel!("moveToEndOfParagraph:"), sel!("moveToRightEndOfLine:")]) {
            editor.move_to_end(false);
        } else if is(&[
            sel!("moveToBeginningOfLineAndModifySelection:"),
            sel!("moveToBeginningOfParagraphAndModifySelection:"),
            sel!("moveToLeftEndOfLineAndModifySelection:"),
        ]) {
            editor.move_to_start(true);
        } else if is(&[
            sel!("moveToEndOfLineAndModifySelection:"),
            sel!("moveToEndOfParagraphAndModifySelection:"),
            sel!("moveToRightEndOfLineAndModifySelection:"),
        ]) {
            editor.move_to_end(true);
        } else if is(&[sel!("selectAll:")]) {
            editor.select_all();
        } else if is(&[sel!("deleteBackward:"), sel!("deleteBackwardByDecomposingPreviousCharacter:")]) {
            editor.delete_backward();
        } else if is(&[sel!("deleteForward:")]) {
            editor.delete_forward();
        } else if is(&[sel!("deleteWordBackward:")]) {
            editor.delete_word_backward();
        } else if is(&[sel!("deleteWordForward:")]) {
            editor.delete_word_forward();
        } else if is(&[sel!("deleteToBeginningOfLine:"), sel!("deleteToBeginningOfParagraph:")]) {
            editor.delete_to_start();
        } else if is(&[sel!("deleteToEndOfLine:"), sel!("deleteToEndOfParagraph:")]) {
            editor.delete_to_end();
        } else {
            drop(editor);
            app().popup.run_command(selector);
            return;
        }
    }
    let editor = field.editor.borrow();
    if !editor.same_text(&before) {
        drop(editor);
        edited(view);
    } else if *editor != before {
        drop(editor);
        moved(view);
    }
}

// Mouse

// A click puts the caret there, ⇧-click selects up to it, a double-click selects a word, a
// triple-click all of it, and dragging selects.
unsafe extern "C" fn mouse_down(view: Id, _: Sel, event: Id) {
    let field = field(view);
    unsafe {
        let window: Id = msg![view, window];
        if !window.is_null() {
            let _: bool = msg![window, makeFirstResponder: view];
        }
    }
    if !field.marked.borrow().is_empty() {
        return;
    }
    let Some(position) = position_of(view, event) else { return };
    let (clicks, flags): (isize, usize) = unsafe { (msg![event, clickCount], msg![event, modifierFlags]) };
    {
        let mut editor = field.editor.borrow_mut();
        match clicks {
            2 => {
                let (lower, upper) = editor.word_at(position as isize);
                editor.select(lower as isize, upper as isize);
            }
            3.. => editor.select_all(),
            _ => editor.move_to(position as isize, flags & NS_EVENT_MODIFIER_FLAG_SHIFT != 0),
        }
    }
    moved(view);
}

unsafe extern "C" fn mouse_dragged(view: Id, _: Sel, event: Id) {
    let field = field(view);
    let clicks: isize = unsafe { msg![event, clickCount] };
    if !field.marked.borrow().is_empty() || clicks > 1 {
        return;
    }
    let Some(position) = position_of(view, event) else { return };
    field.editor.borrow_mut().move_to(position as isize, true);
    moved(view);
}

fn position_of(view: Id, event: Id) -> Option<usize> {
    let field = field(view);
    let line = field.line.borrow();
    let Some(line) = line.as_ref() else { return Some(0) };
    let x = location(view, event).x - TEXT_X + field.scroll_x.get();
    let offset = unsafe { CTLineGetStringIndexForPosition(line.get(), point(x.max(0.0).min(field.shown_width.get()), 0.0)) };
    if offset == K_CF_NOT_FOUND { None } else { Some(field.editor.borrow().position(offset)) }
}

unsafe extern "C" fn reset_cursor_rects(view: Id, _: Sel) {
    let b = bounds(view);
    unsafe {
        let cursor: Id = msg![cls!(NSCursor), IBeamCursor];
        call![view, addCursorRect: rect(TEXT_X - 4.0, 0.0, (b.size.width - TEXT_X).max(0.0), b.size.height), cursor: cursor];
    }
}

// NSTextInputClient

fn insert(view: Id, text: &str, replacement: Option<NSRange>) {
    let field = field(view);
    let text = single_line(text);
    let had_composition = !field.marked.borrow().is_empty();
    field.marked.borrow_mut().clear();
    {
        let mut editor = field.editor.borrow_mut();
        if let Some(range) = replacement {
            let lower = editor.position(range.location as isize);
            let upper = editor.position((range.location + range.length) as isize);
            editor.replace(lower as isize, upper as isize, &text);
        } else if !text.is_empty() {
            editor.insert(&text);
        } else {
            if had_composition {
                set_needs_display(view);
            }
            return;
        }
    }
    edited(view);
}

unsafe extern "C" fn insert_text(view: Id, _: Sel, string: Id, replacement: NSRange) {
    let replacement = (replacement.location != NOT_FOUND).then_some(replacement);
    insert(view, &text_of(string), replacement);
}

unsafe extern "C" fn set_marked_text(view: Id, _: Sel, string: Id, _: NSRange, _: NSRange) {
    let field = field(view);
    let had_selection = field.editor.borrow().has_selection();
    if had_selection {
        // a composition replaces the selection, as typing does
        field.editor.borrow_mut().delete_backward();
        app().popup.query_changed();
    }
    *field.marked.borrow_mut() = single_line(&text_of(string));
    set_needs_display(view);
}

unsafe extern "C" fn unmark_text(view: Id, _: Sel) {
    let field = field(view);
    if field.marked.borrow().is_empty() {
        return;
    }
    let marked = core::mem::take(&mut *field.marked.borrow_mut());
    field.editor.borrow_mut().insert(&marked);
    edited(view);
}

unsafe extern "C" fn selected_range(view: Id, _: Sel) -> NSRange {
    let field = field(view);
    let editor = field.editor.borrow();
    let marked = field.marked.borrow();
    if !marked.is_empty() {
        return NSRange { location: editor.utf16_offset(editor.caret() as isize) + utf16_len(&marked), length: 0 };
    }
    let (lower, upper) = editor.selection();
    let lower = editor.utf16_offset(lower as isize);
    NSRange { location: lower, length: editor.utf16_offset(upper as isize) - lower }
}

unsafe extern "C" fn marked_range(view: Id, _: Sel) -> NSRange {
    let field = field(view);
    let marked = field.marked.borrow();
    if marked.is_empty() {
        return NSRange { location: NOT_FOUND, length: 0 };
    }
    let editor = field.editor.borrow();
    NSRange { location: editor.utf16_offset(editor.caret() as isize), length: utf16_len(&marked) }
}

unsafe extern "C" fn has_marked_text(view: Id, _: Sel) -> bool {
    !field(view).marked.borrow().is_empty()
}

/// The text as shown: the composition sits at the caret. Also the length of what comes before it,
/// in UTF-16 units.
fn shown(field: &SearchField) -> (String, usize) {
    let editor = field.editor.borrow();
    let units = editor.units();
    let split = editor.utf16_offset(editor.caret() as isize);
    let mut text = from_utf16(&units[..split]);
    text.push_str(&field.marked.borrow());
    text.push_str(&from_utf16(&units[split..]));
    (text, split)
}

unsafe extern "C" fn attributed_substring(view: Id, _: Sel, range: NSRange, actual: *mut NSRange) -> Id {
    let (all, _) = shown(field(view));
    unsafe {
        let all = ns(&all);
        let length: usize = msg![all, length];
        let clipped = NSIntersectionRange(range, NSRange { location: 0, length });
        if !actual.is_null() {
            *actual = clipped;
        }
        let part: Id = msg![all, substringWithRange: clipped];
        let text: Id = msg![cls!(NSAttributedString), alloc];
        let text: Id = msg![text, initWithString: part];
        msg![text, autorelease]
    }
}

unsafe extern "C" fn valid_attributes(_: Id, _: Sel) -> Id {
    unsafe { msg![cls!(NSArray), array] }
}

// Input methods put their candidate window at the caret.
unsafe extern "C" fn first_rect(view: Id, _: Sel, range: NSRange, actual: *mut NSRange) -> CGRect {
    unsafe {
        if !actual.is_null() {
            *actual = range;
        }
        let local = rect(field(view).caret_x.get(), 0.0, 1.0, bounds(view).size.height);
        let window: Id = msg![view, window];
        if window.is_null() {
            return ZERO_RECT;
        }
        let in_window: CGRect = msg![view, convertRect: local, toView: NIL];
        msg![window, convertRectToScreen: in_window]
    }
}

unsafe extern "C" fn character_index(view: Id, _: Sel, at: CGPoint) -> usize {
    let field = field(view);
    let line = field.line.borrow();
    let Some(line) = line.as_ref() else { return NOT_FOUND };
    unsafe {
        let window: Id = msg![view, window];
        if window.is_null() {
            return NOT_FOUND;
        }
        let in_window: CGPoint = msg![window, convertPointFromScreen: at];
        let local: CGPoint = msg![view, convertPoint: in_window, fromView: NIL];
        let offset = CTLineGetStringIndexForPosition(line.get(), point(local.x - TEXT_X + field.scroll_x.get(), 0.0));
        if offset == K_CF_NOT_FOUND { NOT_FOUND } else { offset as usize }
    }
}

unsafe extern "C" fn trait_no(_: Id, _: Sel) -> isize {
    NS_TEXT_INPUT_TRAIT_TYPE_NO
}

unsafe extern "C" fn trait_set(_: Id, _: Sel, _: isize) {}

unsafe extern "C" fn writing_tools_none(_: Id, _: Sel) -> isize {
    NS_WRITING_TOOLS_BEHAVIOR_NONE
}

// Drawing

unsafe extern "C" fn draw(view: Id, _: Sel, _: CGRect) {
    let context = current_context();
    if context.is_null() {
        return;
    }
    let field = field(view);
    let b = bounds(view);
    let height = b.size.height;
    let font = field_font();
    draw_glyph(Glyph::Search, rect(18.0, round((height - 18.0) / 2.0), 18.0, 18.0), secondary_label_color());
    let mut right = b.size.width - 18.0;
    let badge = field.badge.get();
    if !badge.is_empty() {
        let width = text_width(badge, 12.0, weight_medium()) + 16.0;
        let pill = rect(right - width, round((height - 22.0) / 2.0), width, 22.0);
        set_fill(with_alpha(label_color(), 0.08));
        fill_rounded(pill, 11.0);
        draw_label(badge, pill.min_x() + 8.0, pill.mid_y(), 12.0, weight_medium(), secondary_label_color());
        right = pill.min_x() - 10.0;
    }
    let available = right - TEXT_X;
    let caret_height = 24.0;
    let caret_top = round((height - caret_height) / 2.0);

    if field.editor.borrow().is_empty() && field.marked.borrow().is_empty() {
        // The caret stands just before the placeholder, not over its first letter.
        let placeholder = make_emphasized_line(field.placeholder.get(), font, font, &[], available - 4.0);
        let color = resolved(view, tertiary_label_color());
        draw_line(context, placeholder.get(), TEXT_X + 4.0, 0.0, height, font, color.get());
        *field.line.borrow_mut() = None;
        field.shown_width.set(0.0);
        field.scroll_x.set(0.0);
        field.caret_x.set(TEXT_X);
        set_fill(accent_color());
        fill_rect(rect(TEXT_X, caret_top, 2.0, caret_height));
        return;
    }

    let (text, before) = shown(field);
    let marked_length = utf16_len(&field.marked.borrow());
    let string = ns(&text);
    let attributed = context_colored(string.id(), font);
    if marked_length > 0 {
        unsafe {
            let single: Id = msg![cls!(NSNumber), numberWithInteger: K_CT_UNDERLINE_STYLE_SINGLE];
            let range = NSRange { location: before, length: marked_length };
            call![attributed, addAttribute: kCTUnderlineStyleAttributeName as Id, value: single, range: range];
        }
    }
    let line = unsafe { CFRef::adopt(CTLineCreateWithAttributedString(attributed.id())) };
    let width = line_width(line.get());
    let caret_offset = unsafe { CTLineGetOffsetForStringIndex(line.get(), (before + marked_length) as isize, ptr::null_mut()) };
    field.shown_width.set(width);

    // Long text scrolls so that the caret stays in view.
    let room = available - 3.0;
    let mut scroll_x = field.scroll_x.get();
    if width <= room {
        scroll_x = 0.0;
    } else {
        if caret_offset - scroll_x > room {
            scroll_x = caret_offset - room;
        }
        if caret_offset - scroll_x < 0.0 {
            scroll_x = caret_offset;
        }
        scroll_x = scroll_x.max(0.0).min(width - room);
    }
    field.scroll_x.set(scroll_x);

    let (has_selection, lower, upper) = {
        let editor = field.editor.borrow();
        let (lower, upper) = editor.selection();
        (editor.has_selection(), editor.utf16_offset(lower as isize), editor.utf16_offset(upper as isize))
    };
    unsafe {
        CGContextSaveGState(context);
        CGContextClipToRect(context, rect(TEXT_X - 2.0, 0.0, available + 4.0, height));
        if has_selection && marked_length == 0 {
            let lower = CTLineGetOffsetForStringIndex(line.get(), lower as isize, ptr::null_mut());
            let upper = CTLineGetOffsetForStringIndex(line.get(), upper as isize, ptr::null_mut());
            let window: Id = msg![view, window];
            let key: bool = !window.is_null() && msg![window, isKeyWindow];
            let color: Id = if key {
                msg![cls!(NSColor), selectedTextBackgroundColor]
            } else {
                msg![cls!(NSColor), unemphasizedSelectedTextBackgroundColor]
            };
            set_fill(color);
            fill_rect(rect(TEXT_X + lower - scroll_x, caret_top - 1.0, upper - lower, caret_height + 2.0));
        }
        let color = resolved(view, label_color());
        draw_line(context, line.get(), TEXT_X - scroll_x, 0.0, height, font, color.get());
        CGContextRestoreGState(context);
    }
    *field.line.borrow_mut() = Some(line);

    let caret_x = TEXT_X + caret_offset - scroll_x;
    field.caret_x.set(caret_x);
    if !has_selection || marked_length > 0 {
        set_fill(accent_color());
        fill_rect(rect(round(caret_x), caret_top, 2.0, caret_height));
    }
}

// VoiceOver

unsafe extern "C" fn accessibility_role(_: Id, _: Sel) -> Id {
    unsafe { NSAccessibilityTextFieldRole }
}

unsafe extern "C" fn accessibility_subrole(_: Id, _: Sel) -> Id {
    unsafe { NSAccessibilitySearchFieldSubrole }
}

unsafe extern "C" fn accessibility_label(view: Id, _: Sel) -> Id {
    ns(field(view).placeholder.get()).autorelease()
}

unsafe extern "C" fn accessibility_value(view: Id, _: Sel) -> Id {
    ns(&query(view)).autorelease()
}

unsafe extern "C" fn accessibility_count(view: Id, _: Sel) -> isize {
    field(view).editor.borrow().units().len() as isize
}

unsafe extern "C" fn accessibility_selected_text(view: Id, _: Sel) -> Id {
    ns(&field(view).editor.borrow().selected_text()).autorelease()
}
