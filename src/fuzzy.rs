//! Fuzzy matching of names: every space-separated term must appear in order (not necessarily
//! adjacent) within a short stretch of the name. Matches score higher when they are consecutive,
//! start words, or come early.

use alloc::vec;
use alloc::vec::Vec;

use crate::text::{fold, is_space};

/// A name prepared once and searched on every keystroke.
#[derive(Clone, Debug)]
pub struct Haystack {
    folded: Vec<u32>, // fold() of each character
    kind: Vec<u8>,    // character class of each original character
}

impl Haystack {
    /// The name's length in Unicode scalars.
    pub fn len(&self) -> usize {
        self.folded.len()
    }

    pub fn is_empty(&self) -> bool {
        self.folded.is_empty()
    }
}

const SPACE: u8 = 0;
const DELIMITER: u8 = 1;
const LOWER: u8 = 2;
const UPPER: u8 = 3;
const DIGIT: u8 = 4;
const OTHER: u8 = 5;

fn classify(c: u32) -> u8 {
    match c {
        0x20 | 0x09 | 0x0A | 0x0D | 0xA0 | 0x3000 | 0x2028 | 0x2029 => SPACE,
        0x61..=0x7A => LOWER,
        0x41..=0x5A => UPPER,
        0x30..=0x39 => DIGIT,
        0..=0x7F => DELIMITER,
        0xC0..=0xDE if c != 0xD7 => UPPER,
        0xDF..=0xFF if c != 0xF7 => LOWER,
        _ => OTHER,
    }
}

// Scores follow the spirit of fzf: points per matched character, bonuses where a match starts a
// word, and penalties for gaps.
const MATCH_POINTS: i64 = 16;
const GAP_START: i64 = -3;
const GAP_EXTENSION: i64 = -1;
const BOUNDARY_WHITE: i64 = 10;
const BOUNDARY: i64 = 8;
const CAMEL: i64 = 7;
const CONSECUTIVE: i64 = 4;
const MAX_STARTS: usize = 512;

fn bonus(kind: &[u8], i: usize) -> i64 {
    if i == 0 {
        return BOUNDARY_WHITE;
    }
    let (previous, current) = (kind[i - 1], kind[i]);
    if current == SPACE {
        return 0;
    }
    if previous == SPACE {
        return BOUNDARY_WHITE;
    }
    if previous == DELIMITER && current != DELIMITER {
        return BOUNDARY;
    }
    if previous == LOWER && current == UPPER {
        return CAMEL;
    }
    if previous != DIGIT && current == DIGIT {
        return CAMEL;
    }
    if previous == DIGIT && (current == LOWER || current == UPPER) {
        return CAMEL; // the P of 1Password
    }
    // The last capital of a run starts the next word: the E of BBEdit, the C of 4KCapture.
    if previous == UPPER && current == UPPER && i + 1 < kind.len() && kind[i + 1] == LOWER {
        return CAMEL;
    }
    0
}

fn score(kind: &[u8], positions: &[usize]) -> i64 {
    let mut total = 0;
    let mut chunk = 0; // bonus of the character that opened the current run of consecutive matches
    for k in 0..positions.len() {
        let mut b = bonus(kind, positions[k]);
        if k == 0 {
            b *= 2;
            chunk = b;
        } else if positions[k] == positions[k - 1] + 1 {
            chunk = chunk.max(b).max(CONSECUTIVE);
            b = chunk;
        } else {
            total += GAP_START + GAP_EXTENSION * (positions[k] as i64 - positions[k - 1] as i64 - 2);
            chunk = b;
        }
        total += MATCH_POINTS + b;
    }
    total - (positions[0] as i64 / 4).min(10)
}

/// The best placement of one term, trying each occurrence of its first character as the start.
fn match_term(h: &Haystack, term: &[u32], best: &mut i64, best_positions: &mut Vec<usize>) -> bool {
    let (n, m) = (h.folded.len(), term.len());
    if m > n {
        return false;
    }
    let max_span = (m * 6).max(32);
    let mut positions = vec![0usize; m];
    let mut found = false;
    let mut starts = 0;
    let folded = &h.folded[..];
    let mut s = 0;
    while s + m <= n {
        let start = s;
        s += 1;
        if folded[start] != term[0] {
            continue;
        }
        starts += 1;
        if starts > MAX_STARTS {
            break;
        }
        positions[0] = start;
        let mut j = 1;
        let limit = n.min(start + max_span);
        let mut i = start + 1;
        while j < m && i < limit {
            if folded[i] == term[j] {
                positions[j] = i;
                j += 1;
            }
            i += 1;
        }
        if j < m {
            if limit == n {
                break; // the rest of the name is too short for the term
            }
            continue;
        }
        let value = score(&h.kind, &positions);
        if !found || value > *best {
            *best = value;
            best_positions.clear();
            best_positions.extend_from_slice(&positions);
            found = true;
        }
    }
    found
}

/// The best placement of one term in which every character starts a word or follows the one
/// before it: "gc" finds Google Chrome and "chr" finds Chrome, but "ma" doesn't find Terminal.
/// Dynamic programming over the name, so a better placement later in the name (the s of Store
/// rather than of Messages) is never missed.
fn match_term_at_words(h: &Haystack, term: &[u32], best: &mut i64, best_positions: &mut Vec<usize>) -> bool {
    let (n, m) = (h.folded.len().min(256), term.len());
    if m == 0 || m > n {
        return false;
    }
    const INVALID: i64 = i64::MIN / 2;
    let folded = &h.folded[..];
    let kind = &h.kind[..];
    let mut previous = vec![INVALID; n];
    let mut current = vec![INVALID; n];
    let mut from = vec![-1i16; m * n]; // the previous character's position, for each placement
    for i in 0..n {
        if folded[i] == term[0] {
            let b = bonus(kind, i);
            if b > 0 {
                previous[i] = MATCH_POINTS + 2 * b - (i as i64 / 4).min(10);
            }
        }
    }
    for j in 1..m {
        current.fill(INVALID);
        // The best earlier placement with a gap before i, as score + position (gaps cost one
        // point each).
        let mut best_earlier = INVALID;
        let mut best_earlier_at: isize = -1;
        for i in 1..n {
            if i >= 2 && previous[i - 2] > INVALID && previous[i - 2] + (i as i64 - 2) > best_earlier {
                best_earlier = previous[i - 2] + (i as i64 - 2);
                best_earlier_at = i as isize - 2;
            }
            if folded[i] != term[j] {
                continue;
            }
            let b = bonus(kind, i);
            if previous[i - 1] > INVALID {
                // right after the previous character
                current[i] = previous[i - 1] + MATCH_POINTS + b.max(CONSECUTIVE);
                from[j * n + i] = (i - 1) as i16;
            }
            if b > 0 && best_earlier_at >= 0 {
                // the start of a later word
                let score = best_earlier - i as i64 + GAP_START + 2 + MATCH_POINTS + b;
                if score > current[i] {
                    current[i] = score;
                    from[j * n + i] = best_earlier_at as i16;
                }
            }
        }
        core::mem::swap(&mut previous, &mut current);
    }
    let mut end: Option<usize> = None;
    for i in 0..n {
        if previous[i] > INVALID && end.is_none_or(|e| previous[i] > previous[e]) {
            end = Some(i);
        }
    }
    let Some(end) = end else { return false };
    *best = previous[end];
    best_positions.clear();
    best_positions.resize(m, 0);
    let mut i = end;
    for j in (0..m).rev() {
        best_positions[j] = i;
        if j > 0 {
            i = from[j * n + i] as usize;
        }
    }
    true
}

pub fn prepare(text: &str) -> Haystack {
    Haystack {
        folded: text.chars().map(|c| fold(c as u32)).collect(),
        kind: text.chars().map(|c| classify(c as u32)).collect(),
    }
}

pub struct Query {
    terms: Vec<Vec<u32>>,
}

impl Query {
    pub fn new(text: &str) -> Query {
        let mut terms = Vec::new();
        let mut term = Vec::new();
        for c in text.chars() {
            let c = c as u32;
            if is_space(c) {
                if !term.is_empty() {
                    terms.push(core::mem::take(&mut term));
                }
            } else {
                term.push(fold(c));
            }
        }
        if !term.is_empty() {
            terms.push(term);
        }
        Query { terms }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// True when every term matches. `positions` receives the matched character indices in
    /// ascending order. With `at_words`, each character of a term must start a word or follow the
    /// one before it.
    pub fn matches(&self, text: &Haystack, score: &mut i64, positions: &mut Vec<usize>, at_words: bool) -> bool {
        *score = 0;
        positions.clear();
        let mut best = Vec::new();
        for term in &self.terms {
            let mut term_score = 0;
            let found = if at_words {
                match_term_at_words(text, term, &mut term_score, &mut best)
            } else {
                match_term(text, term, &mut term_score, &mut best)
            };
            if !found {
                return false;
            }
            *score += term_score;
            positions.extend_from_slice(&best);
        }
        positions.sort_unstable();
        positions.dedup();
        true
    }
}
