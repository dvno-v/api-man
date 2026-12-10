//! Find in a response body (Ctrl+F): where the query occurs in the text on
//! screen, which match is current, and moving between them. Pure, so the cap
//! that keeps a one-letter search of a 5 MB body cheap is tested directly.

use std::ops::Range;
use std::sync::{Arc, Weak};

use crate::body_view::BodyView;

/// Most matches found. A one-letter query in a 5 MB body would otherwise
/// mark millions of spans.
pub const MAX_MATCHES: usize = 10_000;

/// Byte ranges where `query` occurs in `text`, ignoring ASCII case, in
/// order and not overlapping. At most [`MAX_MATCHES`].
pub fn find_all(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    // ASCII lowercasing keeps every byte where it was, so the offsets found
    // in the copy are offsets in `text`, on character boundaries.
    let haystack = text.to_ascii_lowercase();
    let needle = query.to_ascii_lowercase();
    haystack.match_indices(&needle).take(MAX_MATCHES).map(|(at, m)| at..at + m.len()).collect()
}

/// The same ranges counted in characters, which is how the editor places a
/// cursor. One pass over the text, however many ranges.
pub fn char_ranges(text: &str, bytes: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut chars = 0;
    let mut at = 0;
    let mut advance = |to: usize| {
        chars += text[at..to].chars().count();
        at = to;
        chars
    };
    bytes
        .iter()
        .map(|r| {
            let start = advance(r.start);
            start..advance(r.end)
        })
        .collect()
}

/// The find bar's state, for the open collection.
#[derive(Default)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    /// The current match, an index into `matches`.
    pub current: usize,
    /// Matches in the shown text, in bytes.
    pub matches: Vec<Range<usize>>,
    /// The same, in characters.
    pub chars: Vec<Range<usize>>,
    /// The body and query `matches` were found for.
    searched: Option<(Weak<BodyView>, String)>,
    /// Scroll the current match into view on the next frame.
    pub reveal: bool,
    /// Focus the query field on the next frame.
    pub focus: bool,
}

impl FindState {
    /// Opens the bar with the query field focused.
    pub fn show(&mut self) {
        self.open = true;
        self.focus = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.matches.clear();
        self.chars.clear();
        self.searched = None;
    }

    /// Searches `view` again if it or the query changed. A new query or body
    /// starts at its first match. Returns whether anything changed.
    pub fn update(&mut self, view: &Arc<BodyView>) -> bool {
        let same = self.searched.as_ref().is_some_and(|(v, q)| std::ptr::eq(v.as_ptr(), Arc::as_ptr(view)) && *q == self.query);
        if same {
            return false;
        }
        self.matches = find_all(&view.text, &self.query);
        self.chars = char_ranges(&view.text, &self.matches);
        self.current = 0;
        self.reveal = !self.matches.is_empty();
        self.searched = Some((Arc::downgrade(view), self.query.clone()));
        true
    }

    /// Moves to the next match (`1`) or the previous one (`-1`), wrapping.
    pub fn step(&mut self, by: isize) {
        if self.matches.is_empty() {
            return;
        }
        self.current = (self.current as isize + by).rem_euclid(self.matches.len() as isize) as usize;
        self.reveal = true;
    }

    /// "3 of 17", "No matches", or nothing while the query is empty.
    pub fn count_label(&self) -> String {
        match self.matches.len() {
            _ if self.query.is_empty() => String::new(),
            0 => "No matches".into(),
            n => format!("{} of {n}{}", self.current + 1, if n >= MAX_MATCHES { "+" } else { "" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code_editor::Lang;

    fn view(text: &str) -> Arc<BodyView> {
        Arc::new(BodyView { text: text.into(), lang: Lang::Plain, wrap: true, notice: None })
    }

    #[test]
    fn finds_every_match_ignoring_case() {
        let text = "{\"Error\": \"unauthorized\", \"error_code\": 401}";
        let found: Vec<&str> = find_all(text, "error").iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(found, ["Error", "error"]);
        assert!(find_all(text, "").is_empty());
        assert!(find_all(text, "missing").is_empty());
        // Not overlapping: "aaaa" holds "aa" twice, not three times.
        assert_eq!(find_all("aaaa", "aa"), [0..2, 2..4]);
    }

    #[test]
    fn offsets_stay_on_character_boundaries_in_unicode_text() {
        let text = "ünïcödé: Ünïcödé ✓ ok OK";
        for r in find_all(text, "ok").into_iter().chain(find_all(text, "cöd")) {
            assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
        }
        assert_eq!(find_all(text, "ok").len(), 2);
        // Non-ASCII letters match as typed.
        assert_eq!(find_all(text, "ü").len(), 1);
        let bytes = find_all(text, "✓");
        assert_eq!(char_ranges(text, &bytes), vec![17..18]);
    }

    #[test]
    fn char_ranges_count_characters_before_each_match() {
        let text = "é a é a";
        let bytes = find_all(text, "a");
        assert_eq!(bytes, [3..4, 8..9]);
        assert_eq!(char_ranges(text, &bytes), [2..3, 6..7]);
    }

    #[test]
    fn a_one_letter_query_in_a_huge_body_is_capped() {
        let text = "a".repeat(5_000_000);
        let started = std::time::Instant::now();
        let found = find_all(&text, "a");
        assert_eq!(found.len(), MAX_MATCHES);
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "{:?}", started.elapsed());
        let mut state = FindState { query: "a".into(), ..FindState::default() };
        state.update(&view(&text));
        assert_eq!(state.count_label(), format!("1 of {MAX_MATCHES}+"));
    }

    #[test]
    fn stepping_wraps_and_a_new_query_or_body_starts_over() {
        let body = view("one two one two one");
        let mut state = FindState { query: "one".into(), ..FindState::default() };
        assert!(state.update(&body));
        assert!(state.reveal, "jumps to the first match");
        assert_eq!(state.count_label(), "1 of 3");
        state.step(-1);
        assert_eq!(state.current, 2, "back from the first is the last");
        state.step(1);
        assert_eq!(state.current, 0);
        state.step(1);
        assert!(!state.update(&body), "nothing to redo");
        assert_eq!(state.current, 1, "kept while nothing changed");

        state.query = "two".into();
        assert!(state.update(&body));
        assert_eq!((state.current, state.matches.len()), (0, 2));

        let other = view("two");
        assert!(state.update(&other), "another response is searched again");
        assert_eq!(state.count_label(), "1 of 1");

        state.query = "zzz".into();
        state.update(&other);
        assert_eq!(state.count_label(), "No matches");
        state.step(1);
        assert_eq!(state.current, 0);
        state.query.clear();
        state.update(&other);
        assert_eq!(state.count_label(), "");
    }
}
