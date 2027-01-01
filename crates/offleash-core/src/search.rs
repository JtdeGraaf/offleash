//! Finds text in code.

use std::ops::Range;
use std::path::Path;

use regex::{Regex, RegexBuilder};

use crate::git::GitError;
use crate::index::Place;
use crate::version::Version;

/// So a big repository is never in memory at once.
const FILES_AT_ONCE: usize = 500;
/// In characters. Generated code can have a whole file on one line.
const LONGEST_LINE: usize = 300;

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

/// A line with the text in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundLine {
    pub place: Place,
    /// Without the spaces around it.
    pub code: String,
}

/// Searches every file of a version, also the ones that didn't change. Stops after `most` lines.
pub fn search_all_files(
    root: &Path,
    version: &Version,
    text: &SearchedText,
    most: usize,
) -> Result<Vec<FoundLine>, GitError> {
    let has_text = |code: &str| text.find_in(code).next().is_some();
    search_lines(root, version, |_| true, has_text, most)
}

/// Every line that fits, in the files that fit. Stops after `most` lines.
pub(crate) fn search_lines(
    root: &Path,
    version: &Version,
    fits_file: impl Fn(&str) -> bool,
    fits_line: impl Fn(&str) -> bool,
    most: usize,
) -> Result<Vec<FoundLine>, GitError> {
    let mut found = Vec::new();
    let mut files = version.list_files(root)?;
    files.retain(|path| fits_file(path));
    for paths in files.chunks(FILES_AT_ONCE) {
        for (path, content) in version.read_files(root, paths.to_vec())? {
            // A picture, or something else without lines.
            if content.contains(&0) {
                continue;
            }
            let content = String::from_utf8_lossy(&content);
            let lines = content.lines().enumerate();
            let hits = lines.filter(|(_, code)| fits_line(code));
            found.extend(
                hits.take(most - found.len())
                    .map(|(number, code)| FoundLine {
                        place: Place {
                            path: path.clone(),
                            line: number + 1,
                        },
                        code: code.trim().chars().take(LONGEST_LINE).collect(),
                    }),
            );
            if found.len() == most {
                return Ok(found);
            }
        }
    }
    Ok(found)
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
