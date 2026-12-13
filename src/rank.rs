//! Which names match a query and in what order, and the memory of what was chosen most recently.

use alloc::string::String;
use alloc::vec::Vec;

use crate::fuzzy::{Haystack, Query};

pub struct Match {
    pub index: usize,          // into the names that were searched
    pub score: i64,
    pub positions: Vec<usize>, // matched characters, for showing them in bold
}

/// The names that match `query`, in the order they are offered.
///
/// Letters must start words or follow each other ("gc" finds Google Chrome, "ma" finds Mail but
/// not Terminal); only when no name matches that way do looser matches count. Among the matches,
/// the ones chosen before come first, the most recently chosen first: the previous selection wins,
/// whatever the letters. `recency[i]` is that place for name `i` (0 for the last one chosen), or
/// None when it was never chosen. The others follow by how well they match, then the shorter
/// name, then alphabetical order.
pub fn rank(query: &str, names: &[&str], haystacks: &[&Haystack], recency: &[Option<usize>], limit: usize) -> Vec<Match> {
    let q = Query::new(query);
    if q.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut matches = Vec::new();
    let mut score = 0;
    let mut positions = Vec::new();
    for at_words in [true, false] {
        if !matches.is_empty() {
            break;
        }
        for (index, haystack) in haystacks.iter().enumerate() {
            if q.matches(haystack, &mut score, &mut positions, at_words) {
                matches.push(Match { index, score, positions: positions.clone() });
            }
        }
    }
    let place = |index: usize| recency.get(index).copied().flatten().unwrap_or(usize::MAX);
    matches.sort_by(|a, b| {
        place(a.index)
            .cmp(&place(b.index))
            .then(b.score.cmp(&a.score))
            .then(haystacks[a.index].len().cmp(&haystacks[b.index].len()))
            .then(names[a.index].cmp(names[b.index]))
    });
    matches.truncate(limit);
    matches
}

/// The apps, notes and pages chosen in Pounce (picked with the arrow keys and opened with Return,
/// or clicked), most recent first. Choosing one moves it to the front; opening the top result with
/// Return alone changes nothing.
#[derive(PartialEq, Debug)]
pub struct Recents {
    paths: Vec<String>,
    capacity: usize,
}

impl Recents {
    pub fn new(capacity: usize) -> Recents {
        Recents { paths: Vec::new(), capacity: capacity.max(1) }
    }

    /// From the list `saved`; empty and repeated entries are skipped.
    pub fn from_saved<S: AsRef<str>>(saved: &[S], capacity: usize) -> Recents {
        let mut recents = Recents::new(capacity);
        for path in saved {
            let path = path.as_ref();
            if path.is_empty() || recents.paths.iter().any(|p| p == path) {
                continue;
            }
            recents.paths.push(String::from(path));
            if recents.paths.len() == recents.capacity {
                break;
            }
        }
        recents
    }

    pub fn paths(&self) -> &[String] {
        &self.paths
    }

    /// 0 for the one chosen last, 1 for the one before, None when it was never chosen.
    pub fn place(&self, path: &str) -> Option<usize> {
        self.paths.iter().position(|p| p == path)
    }

    pub fn record(&mut self, path: &str) {
        if path.is_empty() {
            return;
        }
        self.paths.retain(|p| p != path);
        self.paths.insert(0, String::from(path));
        self.paths.truncate(self.capacity);
    }

    /// One taken out of Pounce loses its place.
    pub fn forget(&mut self, path: &str) {
        self.paths.retain(|p| p != path);
    }
}
