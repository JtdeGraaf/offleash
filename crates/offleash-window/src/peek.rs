use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::rc::Rc;

use gpui_kit::component::diff::{DiffFile, DiffLinePosition, DiffSide, DiffState};
use gpui_kit::{AppContext as _, Context, Entity, SharedString};
use offleash_core::index::Place;
use offleash_core::look::Source;
use offleash_core::origin::LineHistory;
use rust_i18n::t;

use crate::comments::follow_line;
use crate::review::{LoadedReview, jump_to_line};

/// What a link leads to, or where a line comes from, shown while the reader keeps their place.
pub struct Peek {
    pub content: PeekContent,
    /// The line with the link. Null for code that opens below the changes.
    pub under: Option<DiffLinePosition>,
}

pub enum PeekContent {
    Message(SharedString),
    /// Several places, and what happens with the one the reader picks.
    Choice(Rc<[FoundPlace]>, WayToOpen),
    /// Where the line above it comes from.
    Commits(ShownCommits),
    /// A whole file.
    File(Entity<DiffState>),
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
    /// Shows the file as it is now, with the same code in sight. Links would lead to the wrong place otherwise.
    pub fn refresh(&mut self, source: &Source, cx: &mut Context<LoadedReview>) {
        let Self::File(state) = self else {
            return;
        };
        let before = state.read(cx).files().to_vec();
        let place = Place {
            path: before[0].path().to_string(),
            line: 1,
        };
        let now = Self::at(source, &place, 0, cx);
        if let Self::File(new_state) = &now {
            let files = new_state.read(cx).files().to_vec();
            if before[0].source_lines().eq(files[0].source_lines()) {
                return;
            }
            let top = state.read(cx).top_visible_line(DiffSide::Modified);
            if let Some(line) = top.and_then(|top| follow_line(&top, &before, &files)) {
                new_state.update(cx, |state, cx| state.scroll_to_line(line, cx));
            }
        }
        *self = now;
    }

    pub fn choice(source: &Source, places: Vec<Place>, way: WayToOpen) -> Self {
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
        Self::Choice(found.collect(), way)
    }

    /// `lines_above` are shown over the line itself.
    pub fn at(
        source: &Source,
        place: &Place,
        lines_above: usize,
        cx: &mut Context<LoadedReview>,
    ) -> Self {
        let text = match source.version.read_file(&source.root, &place.path) {
            Ok(content) if content.is_empty() || content.contains(&0) => {
                let text = t!("review.no_text", path = place.path);
                return Self::Message(text.to_string().into());
            }
            Ok(content) => String::from_utf8_lossy(&content).into_owned(),
            Err(error) => {
                let text = t!("review.file_not_read", path = place.path, reason = error);
                return Self::Message(text.to_string().into());
            }
        };
        let files = DiffFile::parse(&as_unchanged_patch(&place.path, &text))
            .expect("a patch without changes is valid");
        let position = position_of(place);
        Self::File(cx.new(|cx| {
            let mut state = DiffState::new(files, cx);
            jump_to_line(&mut state, &position, lines_above, cx);
            state
        }))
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
