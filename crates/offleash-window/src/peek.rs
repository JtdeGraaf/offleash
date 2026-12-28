use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use gpui_kit::component::diff::{DiffFile, DiffLinePosition, DiffSide, DiffState};
use gpui_kit::{App, AppContext as _, Entity, SharedString};
use offleash_core::index::{Place, Target};
use offleash_core::look::Source;
use offleash_core::origin::LineHistory;
use offleash_core::search::{FoundLine, SearchedText, search_all_files};
use rust_i18n::t;

use crate::comments::follow_line;
use crate::error_text::ErrorText as _;
use crate::jump::jump_to_line;

/// What a link leads to, or where a line comes from, shown while the reader keeps their place.
pub struct Peek {
    pub content: PeekContent,
    /// The line with the link. Null for code that opens below the changes.
    pub under: Option<DiffLinePosition>,
}

pub enum PeekContent {
    Message(SharedString),
    Choice(PlaceChoice),
    /// Where the line above it comes from.
    Commits(ShownCommits),
    /// A whole file.
    File(Entity<DiffState>),
}

/// Places the reader picks from.
#[derive(Clone)]
pub struct PlaceChoice {
    pub places: Arc<[FoundPlace]>,
    pub title: SharedString,
    /// What happens with the one they pick.
    pub way: WayToOpen,
}

pub struct FoundPlace {
    pub place: Place,
    /// Empty when it could not be read.
    pub code: SharedString,
}

/// What a click on a name does with the code it leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WayToOpen {
    /// Shows it under the line, so the reader keeps their place.
    Inline,
    GoThere,
}

/// The commits of a line, one of them with its whole message.
pub struct ShownCommits {
    pub history: LineHistory,
    pub opened: usize,
}

impl PeekContent {
    /// `lines_above` are shown over the line itself.
    pub fn show(read: ReadCode, lines_above: usize, cx: &mut App) -> Self {
        match read {
            ReadCode::Nothing(text) => Self::Message(text),
            ReadCode::Choice(choice) => Self::Choice(choice),
            ReadCode::File(files, position) => Self::File(cx.new(|cx| {
                let mut state = DiffState::new(files, cx);
                jump_to_line(&mut state, &position, lines_above, cx);
                state
            })),
        }
    }

    /// Shows the file as it is now, with the same code in sight. Links would lead to the wrong place otherwise.
    pub fn refresh(&mut self, read: ReadCode, cx: &mut App) {
        let Self::File(state) = self else {
            return;
        };
        let ReadCode::File(files, _) = &read else {
            *self = Self::show(read, 0, cx);
            return;
        };
        let before = state.read(cx).files();
        if before[0].source_lines().eq(files[0].source_lines()) {
            return;
        }
        let top = state.read(cx).top_visible_line(DiffSide::Modified);
        let line = top.and_then(|top| follow_line(&top, before, files));
        let now = Self::show(read, 0, cx);
        if let (Self::File(state), Some(line)) = (&now, line) {
            state.update(cx, |state, cx| state.scroll_to_line(line, cx));
        }
        *self = now;
    }
}

/// Code that was read to show it.
pub enum ReadCode {
    /// With the reason.
    Nothing(SharedString),
    Choice(PlaceChoice),
    /// A whole file, and the line it is about.
    File(Vec<DiffFile>, DiffLinePosition),
}

impl ReadCode {
    pub fn choice(source: &Source, target: Target, way: WayToOpen) -> Self {
        let Target { places, is_guess } = target;
        let paths: BTreeSet<String> = places.iter().map(|place| place.path.clone()).collect();
        // The places say enough without their code.
        let files: HashMap<String, Vec<u8>> = source
            .version
            .read_files(&source.root, paths.into_iter().collect())
            .unwrap_or_default()
            .into_iter()
            .collect();
        let code_at = |place: &Place| {
            let content = String::from_utf8_lossy(files.get(&place.path)?);
            Some(content.lines().nth(place.line - 1)?.trim().to_owned())
        };
        let found = places.into_iter().map(|place| FoundPlace {
            code: code_at(&place).unwrap_or_default().into(),
            place,
        });
        let places: Arc<[FoundPlace]> = found.collect();
        let count = places.len();
        // Only their name fits when it is a guess.
        let title = if is_guess {
            t!("review.guessed_places", count = count)
        } else {
            t!("review.places", count = count)
        };
        Self::Choice(PlaceChoice {
            places,
            title: title.to_string().into(),
            way,
        })
    }

    pub fn search(source: &Source, text: &str, most: usize) -> Self {
        let Some(searched) = SearchedText::new(text) else {
            return Self::Nothing(t!("search.nothing").to_string().into());
        };
        let found = search_all_files(&source.root, &source.version, &searched, most + 1);
        let mut found = match found {
            Ok(found) => found,
            Err(error) => return Self::Nothing(error.text().into()),
        };
        if found.is_empty() {
            return Self::Nothing(t!("search.nowhere", text = text).to_string().into());
        }
        let has_more = found.len() > most;
        found.truncate(most);
        let count = found.len();
        let title = if has_more {
            t!("search.found_many_in_all_files", text = text, count = count)
        } else {
            t!("search.found_in_all_files", text = text, count = count)
        };
        let places = found
            .into_iter()
            .map(|FoundLine { place, code }| FoundPlace {
                place,
                code: code.into(),
            });
        Self::Choice(PlaceChoice {
            places: places.collect(),
            title: title.to_string().into(),
            way: WayToOpen::Inline,
        })
    }

    pub fn at(source: &Source, place: &Place) -> Self {
        let text = match source.version.read_file(&source.root, &place.path) {
            Ok(content) if content.is_empty() || content.contains(&0) => {
                let text = t!("review.no_text", path = place.path);
                return Self::Nothing(text.to_string().into());
            }
            Ok(content) => String::from_utf8_lossy(&content).into_owned(),
            Err(error) => {
                let text = t!("review.file_not_read", path = place.path, reason = error);
                return Self::Nothing(text.to_string().into());
            }
        };
        let files = DiffFile::parse(&as_unchanged_patch(&place.path, &text))
            .expect("a patch without changes is valid");
        Self::File(files, position_of(place))
    }
}

pub fn position_of(place: &Place) -> DiffLinePosition {
    DiffLinePosition::new(place.path.clone(), DiffSide::Modified, place.line)
}

/// GPUI Kit's diff only takes patches, so unchanged code is a patch in which nothing changes.
fn as_unchanged_patch(path: &str, source: &str) -> String {
    let count = source.split_inclusive('\n').count();
    let mut patch = format!("--- a/{path}\n+++ b/{path}\n@@ -1,{count} +1,{count} @@\n");
    for line in source.split_inclusive('\n') {
        write!(patch, " {line}").expect("writing to a string never fails");
    }
    if !source.ends_with('\n') {
        patch.push_str("\n\\ No newline at end of file\n");
    }
    patch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_code_keeps_every_line() {
        assert_eq!(
            lines_shown("a folder/Page.java", "class Page {\r\n\n-- x\n}\n"),
            ["1 class Page {", "2 ", "3 -- x", "4 }"]
        );
    }

    #[test]
    fn unchanged_code_may_end_without_a_new_line() {
        assert_eq!(lines_shown("a.rs", "one\ntwo"), ["1 one", "2 two"]);
    }

    fn lines_shown(path: &str, source: &str) -> Vec<String> {
        let files = DiffFile::parse(&as_unchanged_patch(path, source)).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path().as_str(), path);
        files[0]
            .source_lines()
            .map(|(position, text)| format!("{} {text}", position.line()))
            .collect()
    }
}
