//! Unit tests for the core: `cargo test`. One test runs every check, in the order of the sections
//! below, and prints how many passed.

use alloc::string::String;
use alloc::vec::Vec;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::calc;
use crate::editor::LineEditor;
use crate::fuzzy::{Query, prepare};
use crate::notes::*;
use crate::rank::{Recents, rank};
use crate::text::{decode_utf8, fold};

static CHECKS: AtomicUsize = AtomicUsize::new(0);
static FAILURES: AtomicUsize = AtomicUsize::new(0);

fn record(ok: bool, what: String, line: u32) {
    CHECKS.fetch_add(1, Ordering::Relaxed);
    if !ok {
        FAILURES.fetch_add(1, Ordering::Relaxed);
        eprintln!("src/tests.rs:{line}: FAILED {what}");
    }
}

macro_rules! check {
    ($condition:expr) => {
        record($condition, String::from(stringify!($condition)), line!())
    };
    ($condition:expr, $($what:tt)+) => {
        record($condition, format!($($what)+), line!())
    };
}

fn calc(text: &str, decimal: char) -> Option<String> {
    calc::evaluate(text, decimal).map(calc::format)
}

macro_rules! expect {
    ($text:expr, $result:expr) => {
        expect!($text, $result, '.')
    };
    ($text:expr, $result:expr, $decimal:expr) => {{
        let text: &str = &$text;
        let expected: Option<&str> = $result;
        let got = calc(text, $decimal);
        record(
            got.as_deref() == expected,
            format!("{} = {}, expected {}", text, got.as_deref().unwrap_or("nil"), expected.unwrap_or("nil")),
            line!(),
        );
    }};
}

/// `recent` lists names in the order they were last chosen, most recent first.
fn ranked(query: &str, names: &[&str], recent: &[&str], limit: usize) -> Vec<String> {
    let recency: Vec<Option<usize>> = names.iter().map(|n| recent.iter().position(|r| r == n)).collect();
    let haystacks: Vec<_> = names.iter().map(|n| prepare(n)).collect();
    let refs: Vec<_> = haystacks.iter().collect();
    rank(query, names, &refs, &recency, limit).iter().map(|m| String::from(names[m.index])).collect()
}

fn r(query: &str, names: &[&str]) -> Vec<String> {
    ranked(query, names, &[], usize::MAX)
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[test]
fn core() {
    calculator();
    formatting();
    matching();
    recents();
    editing();
    text();
    notes();
    let (checks, failures) = (CHECKS.load(Ordering::Relaxed), FAILURES.load(Ordering::Relaxed));
    if failures == 0 {
        println!("All {checks} checks passed");
    }
    assert!(failures == 0, "{failures} of {checks} checks failed");
}

fn calculator() {
    // Arithmetic
    expect!("1+1", Some("2"));
    expect!("2+3*4", Some("14"));
    expect!("(2+3)*4", Some("20"));
    expect!("10/4", Some("2.5"));
    expect!("10 / 4", Some("2.5"));
    expect!("7-10", Some("-3"));
    expect!("2^10", Some("1024"));
    expect!("2**10", Some("1024"));
    expect!("2^3^2", Some("512")); // right-associative
    expect!("-2^2", Some("-4")); // the power binds tighter than the sign
    expect!("(-2)^2", Some("4"));
    expect!("2^-1", Some("0.5"));
    expect!("--3+1", Some("4"));
    expect!("3×4", Some("12"));
    expect!("12÷4", Some("3"));
    expect!("5−2", Some("3")); // U+2212 minus
    expect!("2·3", Some("6"));
    expect!("0.1+0.2", Some("0.3"));
    expect!(".5+.25", Some("0.75"));
    expect!("5.+1", Some("6"));
    expect!("1/3", Some("0.3333333333"));
    expect!("2/3", Some("0.6666666667"));
    expect!("100*1.1", Some("110"));
    expect!("123456789.123456789*1", Some("123456789.123457"));
    expect!("1,000+1", Some("1001")); // grouping commas
    expect!("1,234,567*2", Some("2469134"));
    expect!("1,5+1", None); // a comma that isn't grouping, with "." as the decimal point
    expect!("1,5+1", Some("2.5"), ',');
    expect!("1.5+1", Some("2.5"), ',');
    expect!("[2+3]*2", Some("10"));
    expect!("(2+3", Some("5")); // still being typed
    expect!("((1+2)*(3", Some("9"));
    expect!("2+3)", None);

    // Percent, factorial, powers of ten, implicit multiplication
    expect!("50%", Some("0.5"));
    expect!("200+10%", Some("220"));
    expect!("200-10%", Some("180"));
    expect!("200*10%", Some("20"));
    expect!("50%*2", Some("1"));
    expect!("5!", Some("120"));
    expect!("0!", Some("1"));
    expect!("3!!", Some("720"));
    expect!("2.5!", Some("3.3233509704")); // the gamma function, as in Calculator
    expect!("171!", None); // too large
    expect!("1e3+1", Some("1001"));
    expect!("2.5e-3*2", Some("0.005"));
    expect!("1E2+1", Some("101"));
    expect!("2pi", Some("6.2831853072"));
    expect!("2 pi", Some("6.2831853072"));
    expect!("3(1+2)", Some("9"));
    expect!("(1+2)(3+4)", Some("21"));
    expect!("2e", Some("5.4365636569")); // e is Euler's number when no digits follow
    expect!("2e+1*1", Some("20")); // but an exponent when they do
    expect!("2e+1", None); // which alone is just a number

    // Functions and constants
    expect!("sqrt(16)", Some("4"));
    expect!("sqrt 16", Some("4"));
    expect!("√16", Some("4"));
    expect!("√(9)+1", Some("4"));
    expect!("sqrt 2^2", Some("2"));
    expect!("sqrt(2)*sqrt(2)", Some("2"));
    expect!("cbrt(27)", Some("3"));
    expect!("sin(0)", Some("0"));
    expect!("sin 30°", Some("0.5"));
    // Angles in degrees, as in Calculator; written with π, or with "rad", they are radians.
    expect!("sin 30", Some("0.5"));
    expect!("sin(30)", Some("0.5"));
    expect!("sin30", Some("0.5"));
    expect!("2sin30", Some("1"));
    expect!("sin(30)^2", Some("0.25"));
    expect!("sin(30)²", Some("0.25"));
    expect!("cos 60", Some("0.5"));
    expect!("cos 90", Some("0")); // exactly, not 6e-17
    expect!("tan 45", Some("1"));
    expect!("tan 90", None); // undefined
    expect!("sin 180", Some("0"));
    expect!("sin(pi/6)", Some("0.5"));
    expect!("sin(π/2)", Some("1"));
    expect!("cos(pi)", Some("-1"));
    expect!("tan(pi/4)", Some("1"));
    expect!("sin(1 rad)", Some("0.8414709848"));
    expect!("sin 90 deg", Some("1"));
    expect!("asin(1)", Some("90"));
    expect!("acos(0.5)", Some("60"));
    expect!("atan(1)", Some("45"));
    expect!("asin(2)", None);
    expect!("sec(60)", Some("2"));
    expect!("csc(30)", Some("2"));
    expect!("cosec 30", Some("2"));
    expect!("cot(45)", Some("1"));
    expect!("cot 0", None);
    expect!("sinh(0)+1", Some("1"));
    expect!("cosh(0)", Some("1"));
    expect!("asinh(0)+1", Some("1"));
    expect!("atanh(0.5)", Some("0.5493061443"));
    // Powers written up high, logarithms to any base, roots of any degree.
    expect!("5²", Some("25"));
    expect!("2³", Some("8"));
    expect!("2¹⁰", Some("1024"));
    expect!("10⁻¹", Some("0.1"));
    expect!("(1+2)²", Some("9"));
    expect!("log(8, 2)", Some("3"));
    expect!("log(8,2)", Some("3"));
    expect!("log(81; 3)", Some("4"));
    expect!("log2(8)", Some("3"));
    expect!("log10(1000)", Some("3"));
    expect!("log100", Some("2"));
    expect!("ln2", Some("0.6931471806"));
    expect!("root(27, 3)", Some("3"));
    expect!("root(-8, 3)", Some("-2"));
    expect!("root(16)", Some("4"));
    expect!("root(16, 0)", None);
    expect!("sqrt16", Some("4"));
    expect!("sqrt(1,000)", None); // between a function's arguments a comma separates them
    expect!("(1,000)*2", Some("2000"));
    expect!("sin(1, 2)", None);
    expect!("log(1, 2, 3)", None);
    // mod, "of" and "x" for times.
    expect!("10 mod 3", Some("1"));
    expect!("-7 mod 3", Some("2"));
    expect!("10 mod 0", None);
    expect!("20% of 150", Some("30"));
    expect!("3x4", Some("12"));
    expect!("3 x 4", Some("12"));
    expect!("(2+3)x4", Some("20"));
    expect!("2x", None);
    expect!("x2", None);
    expect!("xyz", None);
    // Numbers side by side are not a product: addresses, phone numbers, versions, typos.
    expect!("2 3", None);
    expect!("1.000.000", None);
    expect!("1.000.000+1", None);
    expect!("1 000+1", None);
    expect!("192.168.1.1", None);
    expect!("10.15.7", None);
    expect!("555 1234", None);
    expect!("e2", None);
    expect!("(2)3", None);
    // Where "," is the decimal separator, "." groups thousands, as Pounce shows them there.
    expect!("1.234,56*2", Some("2469.12"), ',');
    expect!("1.234,5+1", Some("1235.5"), ',');
    expect!("1.000.000+1", Some("1000001"), ',');
    expect!("1,5*2", Some("3"), ',');
    expect!("log(8;2)", Some("3"), ',');
    expect!("1,5+1", None, '٫'); // another separator: "." still works, "," doesn't
    expect!("1.5+1", Some("2.5"), '٫');
    expect!("1٫5+1", Some("2.5"), '٫');
    // The base of a logarithm, written with a space; bases that don't work.
    expect!("log2 8", Some("3"));
    expect!("log10 100", Some("2"));
    expect!("log 2", Some("0.3010299957"));
    expect!("log(8, 0)", None);
    expect!("log(1, 0)", None);
    expect!("log(8, 1)", None);
    expect!("log(-8, 2)", None);
    expect!("log(1,000)", None);
    // π right after a number belongs to the angle.
    expect!("cos 2pi", Some("1"));
    expect!("sin 2pi", Some("0"));
    expect!("sin 2pi + 1", Some("1"));
    expect!("2 sin 30 cos 60", Some("0.5"));
    // Small results keep their digits; tiny angles stay tiny.
    expect!("2^-29", Some("1.862645149e-9"));
    expect!("1/123456789", Some("8.100000074e-9"));
    expect!("sin(1e-13 rad)", Some("1e-13"));
    expect!("sin 270", Some("-1"));
    expect!("cos 270", Some("0"));
    expect!("tan 270", None);
    expect!("csc 180", None);
    // Hexadecimal.
    expect!("0x1F+1", Some("32"));
    expect!("0xff*2", Some("510"));
    expect!("0x10", None); // a lone number
    expect!("0x+1", Some("0")); // 0 × +1
    for name in ["LG 27", "lb 8"] {
        check!(calc::evaluate(name, '.').is_none(), "{name} is not a calculation");
    }
    for name in
        ["Round", "Log", "Exp", "Sin", "Max", "Pages", "Notion", "Mod", "Of", "Rad", "Deg", "Root", "Floor Plan", "e", "pi", "π"]
    {
        check!(calc::evaluate(name, '.').is_none(), "{name} is not a calculation");
    }
    expect!("cos(0)+1", Some("2"));
    expect!("tan(45°)", Some("1"));
    expect!("log(1000)", Some("3"));
    expect!("ln(e)", Some("1")); // a function makes it a calculation, digits or not
    expect!("ln(e^2)", Some("2"));
    expect!("log2(8)", Some("3"));
    expect!("exp(0)", Some("1"));
    expect!("abs(-5)", Some("5"));
    expect!("round(2.5)", Some("3"));
    expect!("floor(2.7)+ceil(2.1)", Some("5"));
    expect!("pi*2", Some("6.2831853072"));
    expect!("π*1", Some("3.1415926536"));
    expect!("tau/2", Some("3.1415926536"));
    expect!("SQRT(16)", Some("4")); // any case

    // Things that aren't calculations
    expect!("", None);
    expect!("   ", None);
    expect!("42", None); // a lone number
    expect!("-5", None);
    expect!("3.14", None);
    expect!("pi", None);
    expect!("e", None);
    expect!("safari", None);
    expect!("1Password", None);
    expect!("7-Zip", None);
    expect!("Things 3", None);
    expect!("2048", None);
    expect!("1/0", None); // not finite
    expect!("0/0", None);
    expect!("sqrt(-1)", None);
    expect!("log(0)", None);
    expect!("10^400", None);
    expect!("2+", None);
    expect!("*2", None);
    expect!("2**", None);
    expect!("()", None);
    expect!("2 $ 3", None);
    expect!("sin", None);
    expect!("foo(2)", None);
    expect!("(".repeat(200) + "1+1", None); // too deep
    expect!("-".repeat(300) + "1+1", None);
    expect!("1+".repeat(300) + "1", None); // too long
    expect!(String::from("1+1") + &" ".repeat(400), Some("2"));
}

fn formatting() {
    check!(calc::format(0.0) == "0");
    check!(calc::format(-0.0) == "0");
    check!(calc::format(1e15) == "1e15");
    check!(calc::format(1.5e20) == "1.5e20");
    check!(calc::format(-2.5e-12) == "-2.5e-12");
    check!(calc::format(1e-9) == "1e-9");
    check!(calc::format(0.0001) == "0.0001");
    check!(calc::format(0.00005) == "5e-5");
    check!(calc::format(5e-10) == "5e-10");
    check!(calc::format(999999999999999.0) == "999999999999999");
    check!(calc::format(-1234.5) == "-1234.5");
    check!(calc::parts("-1234.5") == ("-", "1234", ".5"), "{:?}", calc::parts("-1234.5"));
    check!(calc::parts("1.5e20") == ("", "1", ".5e20"));
    check!(calc::parts("1e15") == ("", "1", "e15"));
    check!(calc::parts("42") == ("", "42", ""));
}

fn matching() {
    let apps = [
        "Safari",
        "Calculator",
        "Calendar",
        "Google Chrome",
        "Visual Studio Code",
        "System Settings",
        "Zed",
        "Notes",
        "Notion",
        "Activity Monitor",
        "App Store",
        "Messages",
        "Mail",
        "Maps",
        "Music",
        "Xcode",
        "Chess",
        "Zoom",
    ];
    check!(r("saf", &apps) == ["Safari"]);
    check!(r("", &apps).is_empty());
    check!(r("   ", &apps).is_empty());
    check!(r("zz", &apps).is_empty());
    check!(r("ze", &apps).first().map(String::as_str) == Some("Zed"));
    check!(r("cal", &apps) == ["Calendar", "Calculator"], "{:?}", r("cal", &apps)); // same score: shorter first
    check!(r("calc", &apps) == ["Calculator"]);
    check!(r("vsc", &apps).first().map(String::as_str) == Some("Visual Studio Code"), "{:?}", r("vsc", &apps));
    check!(r("chrome", &apps) == ["Google Chrome"]);
    check!(r("gc", &apps).first().map(String::as_str) == Some("Google Chrome"), "{:?}", r("gc", &apps));
    check!(r("ss", &apps).first().map(String::as_str) == Some("System Settings"), "{:?}", r("ss", &apps));
    check!(r("set", &apps).first().map(String::as_str) == Some("System Settings"));
    check!(r("no", &apps)[..2] == ["Notes", "Notion"], "{:?}", r("no", &apps));
    check!(r("m", &apps)[..3] == ["Mail", "Maps", "Music"], "{:?}", r("m", &apps));
    check!(r("ma", &apps) == ["Mail", "Maps"], "{:?}", r("ma", &apps)); // not Messages or Terminal
    check!(r("no", &apps) == ["Notes", "Notion"], "{:?}", r("no", &apps));
    check!(r("ter", &["Terminal", "Center"]) == ["Terminal"]);
    check!(r("ms", &["Messages Store", "Mail"]) == ["Messages Store"]); // the s of Store, found after the s of Messages
    check!(r("gram", &["Telegram", "Grammarly"]) == ["Grammarly"]);
    check!(r("gram", &["Telegram"]) == ["Telegram"]); // looser matches when nothing matches at words
    check!(r("tube", &["YouTube"]) == ["YouTube"]); // capitals inside a name start words too
    check!(r("1p", &["1Password", "Pages"]) == ["1Password"]);
    check!(r("pass", &["Passwords", "1Password"]) == ["Passwords", "1Password"], "{:?}", r("pass", &["Passwords", "1Password"]));
    check!(ranked("pass", &["Passwords", "1Password"], &["1Password"], usize::MAX) == ["1Password", "Passwords"]);
    check!(sorted(r("edit", &["TextEdit", "BBEdit"])) == ["BBEdit", "TextEdit"], "{:?}", r("edit", &["TextEdit", "BBEdit"]));
    check!(sorted(r("do", &["2Do", "Docker"])) == ["2Do", "Docker"]);
    check!(sorted(r("cap", &["CapCut", "4KCapture"])) == ["4KCapture", "CapCut"]);
    check!(ranked("ma", &["Mail", "Terminal"], &["Terminal"], usize::MAX) == ["Mail"]); // a loose match doesn't jump in
    let (mut word_score, mut word_positions) = (0, Vec::new());
    check!(
        Query::new("gc").matches(&prepare("Google Chrome"), &mut word_score, &mut word_positions, true) && word_positions == [0, 7]
    );
    check!(
        Query::new("ms").matches(&prepare("Messages Store"), &mut word_score, &mut word_positions, true)
            && word_positions == [0, 9],
        "{word_positions:?}"
    );
    check!(!Query::new("ma").matches(&prepare("Terminal"), &mut word_score, &mut word_positions, true));
    check!(r("app st", &apps) == ["App Store"]);
    check!(r("store app", &apps) == ["App Store"]); // terms in any order
    check!(r("MUSIC", &apps) == ["Music"]);
    check!(ranked("c", &apps, &[], 2).len() == 2);
    check!(ranked("c", &apps, &[], 0).is_empty());
    // The app opened last time for these letters comes first.
    check!(ranked("cal", &apps, &["Calculator"], usize::MAX) == ["Calculator", "Calendar"]);
    check!(ranked("saf", &apps, &["Calculator"], usize::MAX) == ["Safari"]); // only if it matches
    // The previous selection wins, whatever the letters: the app opened last comes first wherever
    // it matches, even when another one matches better.
    let both = ["Notes", "Notion"];
    check!(r("no", &both) == ["Notes", "Notion"]);
    check!(ranked("no", &both, &["Notion"], usize::MAX) == ["Notion", "Notes"]);
    check!(ranked("n", &both, &["Notion"], usize::MAX) == ["Notion", "Notes"]);
    check!(ranked("not", &both, &["Notion"], usize::MAX) == ["Notion", "Notes"]);
    check!(ranked("no", &both, &["Notes", "Notion"], usize::MAX) == ["Notes", "Notion"]); // a newer pick takes the top
    check!(ranked("note", &both, &["Notion"], usize::MAX) == ["Notes"]); // Notion doesn't match "note"
    let s3 = ["Safari", "Slack", "System Settings"];
    check!(r("s", &s3) == ["Slack", "Safari", "System Settings"]); // equal matches: the shorter name first
    check!(ranked("s", &s3, &["Safari"], usize::MAX) == ["Safari", "Slack", "System Settings"]);
    check!(ranked("s", &s3, &["System Settings", "Safari"], usize::MAX) == ["System Settings", "Safari", "Slack"]);
    check!(ranked("sa", &s3, &["Slack"], usize::MAX) == ["Safari"]); // only apps that match
    check!(ranked("s", &s3, &["Zed"], usize::MAX) == ["Slack", "Safari", "System Settings"]); // history of other apps changes nothing
    check!(ranked("s", &s3, &["Safari"], 1) == ["Safari"]);
    // Even a worse match comes first once it was opened last.
    check!(r("no", &["Notes", "Sticky Notes"]) == ["Notes", "Sticky Notes"]);
    check!(ranked("no", &["Notes", "Sticky Notes"], &["Sticky Notes"], usize::MAX) == ["Sticky Notes", "Notes"]);
    // Accents and other scripts.
    check!(r("e", &["Éditeur"]) == ["Éditeur"]);
    check!(r("cafe", &["Café Notes", "Code"]) == ["Café Notes"]);
    check!(r("тест", &["Тестер"]) == ["Тестер"]);
    check!(r("日本", &["日本語アプリ"]) == ["日本語アプリ"]);
    // Matched characters, for bold.
    let (mut score, mut positions) = (0, Vec::new());
    check!(
        Query::new("gc").matches(&prepare("Google Chrome"), &mut score, &mut positions, false) && positions == [0, 7],
        "{positions:?}"
    );
    check!(Query::new("ze").matches(&prepare("Zed"), &mut score, &mut positions, false) && positions == [0, 1]);
    check!(!Query::new("x").matches(&prepare(""), &mut score, &mut positions, false));
    // A long name with many candidate starts.
    let long = "a".repeat(300) + "b";
    check!(r("ab", &[&long]) == [long.clone()]);
    check!(r("ab", &[&"a".repeat(100_000)]).is_empty());
}

fn recents() {
    let mut recents = Recents::new(3);
    check!(recents.place("/Applications/Safari.app").is_none());
    recents.record("/Applications/Safari.app");
    recents.record("/Applications/Slack.app");
    check!(recents.paths() == ["/Applications/Slack.app", "/Applications/Safari.app"]);
    check!(recents.place("/Applications/Slack.app") == Some(0) && recents.place("/Applications/Safari.app") == Some(1));
    recents.record("/Applications/Safari.app"); // opened again: back to the front, once
    check!(recents.paths() == ["/Applications/Safari.app", "/Applications/Slack.app"]);
    recents.record("/Applications/Zed.app");
    recents.record("/Applications/Notes.app"); // over capacity: the oldest goes
    check!(recents.paths() == ["/Applications/Notes.app", "/Applications/Zed.app", "/Applications/Safari.app"]);
    recents.record("");
    check!(recents.paths().len() == 3);
    recents.forget("/Applications/Zed.app");
    check!(recents.paths() == ["/Applications/Notes.app", "/Applications/Safari.app"]);
    check!(Recents::from_saved(recents.paths(), 3) == recents);
    check!(Recents::from_saved(&["/a.app", "", "/b.app", "/a.app"], 500).paths() == ["/a.app", "/b.app"]);
}

fn editing() {
    let mut line = LineEditor::new("hello world");
    check!(line.caret() == 11 && !line.has_selection());
    line.move_left(false);
    line.move_left(false);
    check!(line.caret() == 9);
    line.insert("X");
    check!(line.text() == "hello worXld" && line.caret() == 10);
    line.move_to_start(false);
    check!(line.caret() == 0);
    line.move_to_end(false);
    check!(line.caret() == 12);
    line = LineEditor::new("hello world");
    line.move_word_left(false);
    check!(line.caret() == 6, "⌥← to the start of world: {}", line.caret());
    line.move_word_left(false);
    check!(line.caret() == 0);
    line.move_word_left(false);
    check!(line.caret() == 0); // stays at the start
    line.move_word_right(false);
    check!(line.caret() == 5, "⌥→ to the end of hello: {}", line.caret());
    line.move_word_right(false);
    check!(line.caret() == 11);
    line.move_word_right(false);
    check!(line.caret() == 11); // stays at the end
    line = LineEditor::new("12.5+3");
    line.move_word_left(false);
    check!(line.caret() == 5);
    line.move_word_left(false);
    check!(line.caret() == 0, "12.5 is one word: {}", line.caret());
    line = LineEditor::new("sin(30) + 2");
    line.move_word_left(false);
    line.move_word_left(false);
    check!(line.caret() == 4, "{}", line.caret());
    // Selecting.
    line = LineEditor::new("abcdef");
    line.move_left(true);
    line.move_left(true);
    line.move_left(true);
    check!(line.selection() == (3, 6) && line.selected_text() == "def");
    line.insert("X");
    check!(line.text() == "abcX" && line.caret() == 4 && !line.has_selection());
    line = LineEditor::new("abcdef");
    line.move_word_left(true);
    check!(line.selected_text() == "abcdef");
    line.move_left(false);
    check!(line.caret() == 0 && !line.has_selection()); // ← collapses a selection to its start
    line.move_to_end(true);
    line.move_right(false);
    check!(line.caret() == 6 && !line.has_selection()); // → collapses it to its end
    line.select_all();
    check!(line.selected_text() == "abcdef");
    line.delete_backward();
    check!(line.text().is_empty() && line.caret() == 0);
    line = LineEditor::new("abcdef");
    line.move_to(2, false);
    line.move_to_end(true);
    check!(line.selection() == (2, 6));
    line.move_to_start(true);
    check!(line.selection() == (0, 2) && line.anchor() == 2);
    // Deleting.
    line = LineEditor::new("open safari");
    line.delete_word_backward();
    check!(line.text() == "open ", "{}", line.text());
    line.delete_word_backward();
    check!(line.text().is_empty(), "{}", line.text());
    line = LineEditor::new("abcdef");
    line.move_to(3, false);
    line.delete_to_start();
    check!(line.text() == "def" && line.caret() == 0);
    line = LineEditor::new("abcdef");
    line.move_to(3, false);
    line.delete_to_end();
    check!(line.text() == "abc" && line.caret() == 3);
    line = LineEditor::new("abc");
    line.move_to(0, false);
    line.delete_forward();
    check!(line.text() == "bc" && line.caret() == 0);
    line.delete_backward();
    check!(line.text() == "bc"); // nothing before the caret
    line.move_to_end(false);
    line.delete_forward();
    check!(line.text() == "bc"); // nothing after it
    line = LineEditor::new("one two three");
    line.move_to(4, false);
    line.delete_word_forward();
    check!(line.text() == "one  three", "{}", line.text());
    line = LineEditor::new("one two");
    line.move_to(1, false);
    line.move_word_right(true);
    line.delete_word_backward(); // a selection goes first
    check!(line.text() == "o two", "{}", line.text());
    // Characters as people see them, and UTF-16 for Core Text.
    line = LineEditor::new("a👍🏽b");
    check!(line.count() == 3);
    line.move_left(false);
    line.delete_backward();
    check!(line.text() == "ab" && line.caret() == 1);
    line = LineEditor::new("a👍🏽b");
    check!(line.utf16_offset(0) == 0 && line.utf16_offset(1) == 1 && line.utf16_offset(2) == 5 && line.utf16_offset(3) == 6);
    check!(line.position(5) == 2 && line.position(3) == 2 && line.position(99) == 3);
    line.replace(1, 2, "é");
    check!(line.text() == "aéb" && line.caret() == 2);
    line.replace(5, 9, "!"); // clamped
    check!(line.text() == "aéb!");
    line.move_to(-5, false);
    check!(line.caret() == 0);
    line.move_to(99, false);
    check!(line.caret() == 4);
}

fn text() {
    check!(decode_utf8("aé€😀".as_bytes()) == [0x61, 0xE9, 0x20AC, 0x1F600]);
    check!(decode_utf8(&[0xFF, 0x41, 0xC3]) == [0xFFFD, 0x41, 0xFFFD]);
    check!(decode_utf8(&[0xC0, 0x80]) == [0xFFFD, 0xFFFD]); // overlong
    check!(decode_utf8(&[0xED, 0xA0, 0x80]) == [0xFFFD, 0xFFFD, 0xFFFD]); // surrogate
    check!(fold(0x41) == 0x61 && fold(0xC9) == 0x65 && fold(0xD7) == 0xD7 && fold(0x391) == 0x3B1);
}

/// A database laid out like Notes', with the rows given.
fn make_notes_database(path: &str, rows: &str) -> bool {
    let _ = std::fs::remove_file(path);
    let c_path = crate::os::c_path(path);
    let schema = "CREATE TABLE Z_PRIMARYKEY (Z_ENT INTEGER PRIMARY KEY, Z_NAME VARCHAR);
        INSERT INTO Z_PRIMARYKEY VALUES (5, 'ICAttachment'), (12, 'ICNote'), (15, 'ICFolder');
        CREATE TABLE ZICCLOUDSYNCINGOBJECT (Z_PK INTEGER PRIMARY KEY, Z_ENT INTEGER, ZIDENTIFIER VARCHAR, ZTITLE1 VARCHAR,
            ZMARKEDFORDELETION INTEGER, ZFOLDER INTEGER, ZFOLDERTYPE INTEGER, ZMODIFICATIONDATE1 TIMESTAMP);";
    let sql = crate::os::c_path(&(String::from(schema) + rows));
    unsafe {
        let mut database = core::ptr::null_mut();
        let opened = sqlite3_open_v2(
            c_path.as_ptr().cast(),
            &mut database,
            SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE,
            core::ptr::null(),
        );
        if opened != SQLITE_OK {
            sqlite3_close(database);
            return false;
        }
        let ok = sqlite3_exec(database, sql.as_ptr().cast(), core::ptr::null(), core::ptr::null_mut(), core::ptr::null_mut())
            == SQLITE_OK;
        sqlite3_close(database);
        ok
    }
}

fn notes() {
    let note_id = "5E3B0C4A-9D2F-4A61-B8E7-2C1D0F9A6B35";
    check!(note_link(note_id).as_deref() == Some("applenotes:note/5E3B0C4A-9D2F-4A61-B8E7-2C1D0F9A6B35"));
    check!(note_link(&note_id.to_lowercase()).is_some());
    for bad in [
        "",
        "5E3B0C4A9D2F4A61B8E72C1D0F9A6B35",
        "5E3B0C4A-9D2F-4A61-B8E7-2C1D0F9A6B3G",
        "5E3B0C4A-9D2F-4A61-B8E7-2C1D0F9A6B351",
        "../../x",
        "5E3B0C4A-9D2F-4A61-B8E7-2C1D0F9A6B3/",
        "5E3B0C4A-9D2F-4A61-B8E72C1D0F9A6B35-",
    ] {
        check!(note_link(bad).is_none(), "{bad}");
    }
    check!(note_title("  Groceries \n") == "Groceries");
    check!(note_title("Plan\u{FFFC}") == "Plan" && note_title("\u{FFFC} ").is_empty() && note_title("Café ☕️") == "Café ☕️");

    let temporary = std::env::temp_dir().to_string_lossy().into_owned();
    let temporary = if temporary.ends_with('/') { temporary } else { temporary + "/" };
    let notes_path = format!("{temporary}pounce-tests-{}-notes.sqlite", std::process::id());
    let id = |n: usize| format!("A0000000-0000-0000-0000-0000000000{n:02}");
    let made = make_notes_database(
        &notes_path,
        &format!(
            "INSERT INTO ZICCLOUDSYNCINGOBJECT VALUES
            (1, 15, 'F0000000-0000-0000-0000-000000000001', NULL, 0, NULL, 0, NULL),   -- a folder
            (2, 15, 'F0000000-0000-0000-0000-000000000002', NULL, 0, NULL, 1, NULL),   -- Recently Deleted
            (3, 15, 'F0000000-0000-0000-0000-000000000003', NULL, 1, NULL, 0, NULL),   -- a deleted folder
            (10, 12, '{}', 'Groceries', 0, 1, NULL, 300),
            (11, 12, '{}', '  Recipes', NULL, 1, NULL, 500),
            (12, 12, '{}', 'Deleted', 1, 1, NULL, 900),
            (13, 12, '{}', 'In Recently Deleted', 0, 2, NULL, 800),
            (14, 12, '{}', NULL, 0, NULL, NULL, 700),                                 -- an empty stand-in
            (15, 12, '{}', '   ', 0, 1, NULL, 600),
            (16, 12, 'not-a-note-identifier', 'Odd', 0, 1, NULL, 650),
            (17, 12, '{}', 'In a deleted folder', 0, 3, NULL, 640),
            (18, 12, '{}', 'Plan\u{FFFC}', 0, 1, NULL, 100),
            (19, 5, '{}', 'An attachment', 0, 1, NULL, 999);",
            id(1),
            id(2),
            id(3),
            id(4),
            id(5),
            id(6),
            id(7),
            id(8),
            id(9)
        ),
    );
    check!(made, "the test database");
    let note = |id: String, title: &str| Note { id, title: String::from(title) };
    let expected = Ok(alloc::vec![note(id(2), "Recipes"), note(id(1), "Groceries"), note(id(8), "Plan")]);
    check!(read_notes(&notes_path) == expected, "{:?}", read_notes(&notes_path));
    check!(read_notes(&format!("{temporary}pounce-tests-no-such-dir/NoteStore.sqlite")) == Err(NotesError::Missing));
    // A file Pounce may not open answers like the database without Full Disk Access.
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&notes_path, std::fs::Permissions::from_mode(0));
    check!(read_notes(&notes_path) == Err(NotesError::NoAccess));
    let _ = std::fs::set_permissions(&notes_path, std::fs::Permissions::from_mode(0o644));
    // Not a database, or a database without Notes' tables.
    let text_path = format!("{temporary}pounce-tests-{}-text.sqlite", std::process::id());
    let _ = std::fs::write(&text_path, "these are not the notes you are looking for\n");
    check!(read_notes(&text_path) == Err(NotesError::Unreadable));
    check!(make_notes_database(&notes_path, "DROP TABLE Z_PRIMARYKEY;") && read_notes(&notes_path) == Err(NotesError::Unreadable));
    check!(make_notes_database(&notes_path, "") && read_notes(&notes_path) == Ok(Vec::new()));
    let _ = std::fs::remove_file(&notes_path);
    let _ = std::fs::remove_file(&text_path);

    // Notes are ranked with the apps: a note chosen before comes first, as an app would.
    let mixed = ["Notes", "Numbers", "New Ideas"];
    let haystacks: Vec<_> = mixed.iter().map(|n| prepare(n)).collect();
    let refs: Vec<_> = haystacks.iter().collect();
    check!(rank("n", &mixed, &refs, &[], usize::MAX).iter().map(|m| m.index).collect::<Vec<_>>() == [0, 1, 2]);
    check!(rank("n", &mixed, &refs, &[None, None, Some(0)], usize::MAX).iter().map(|m| m.index).collect::<Vec<_>>() == [2, 0, 1]);
}
