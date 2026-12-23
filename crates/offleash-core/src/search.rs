//! Finds text in code.

use std::ops::Range;

use regex::{Regex, RegexBuilder};

/// Text to look for. Capitals don't matter.
pub struct SearchedText(Regex);

impl SearchedText {
    /// Null when there is nothing to look for.
    pub fn new(text: &str) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        // Null for a text that is too long to look for.
        RegexBuilder::new(&regex::escape(text))
            .case_insensitive(true)
            .build()
            .ok()
            .map(Self)
    }

    /// Every place in the line, in bytes.
    pub fn find_in(&self, line: &str) -> impl Iterator<Item = Range<usize>> {
        self.0.find_iter(line).map(|found| found.range())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_text_as_it_is_typed_in_any_case() {
        let find = |text, line| -> Vec<Range<usize>> {
            SearchedText::new(text).unwrap().find_in(line).collect()
        };

        assert_eq!(
            find("room", "Room room = new Rooms();"),
            [0..4, 5..9, 16..20]
        );
        assert_eq!(find("a.b(", "a.b() axb() a.b(x)"), [0..4, 12..16]);
        assert_eq!(find("é", "caf\u{c9} é"), [3..5, 6..8]);
        assert!(find("room", "door").is_empty());
        assert!(SearchedText::new("").is_none());
    }
}
