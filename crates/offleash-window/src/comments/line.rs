use gpui_kit::component::diff::{DiffAnnotation, DiffFile, DiffLinePosition, DiffSide};
use gpui_kit::{ElementId, SharedString};
use offleash_core::comments::{About, CommentPlace, PagePlace, Side};
use similar::{Algorithm, capture_diff_slices};

use crate::jump::diff_side;

/// What a comment is about, as it is on screen.
#[derive(Clone)]
pub enum ShownAbout {
    Everything,
    /// The path.
    File(SharedString),
    Line(CommentedLine),
    Page(PagePlace),
}

impl From<&About> for ShownAbout {
    fn from(about: &About) -> Self {
        match about {
            About::Everything => Self::Everything,
            About::File(path) => Self::File(path.clone().into()),
            About::Lines(place) => Self::Line(place.into()),
            About::Page(place) => Self::Page(place.clone()),
        }
    }
}

impl ShownAbout {
    pub(super) fn to_save(&self) -> About {
        match self {
            Self::Everything => About::Everything,
            Self::File(path) => About::File(path.to_string()),
            Self::Line(line) => About::Lines(line.place()),
            Self::Page(place) => About::Page(place.clone()),
        }
    }

    /// Null when it is not about a file.
    pub fn path(&self) -> Option<&SharedString> {
        match self {
            Self::Everything | Self::Page(_) => None,
            Self::File(path) => Some(path),
            Self::Line(line) => Some(line.position.path()),
        }
    }

    /// Null when it is not about a line.
    pub fn line(&self) -> Option<&CommentedLine> {
        match self {
            Self::Everything | Self::File(_) | Self::Page(_) => None,
            Self::Line(line) => Some(line),
        }
    }

    pub(super) fn follow_code(&mut self, before: &[DiffFile], now: &[DiffFile]) {
        if let Self::Line(line) = self {
            line.follow_code(before, now);
        }
    }

    /// Finds the line without knowing what happened, such as after a restart.
    pub(super) fn find_again(&mut self, files: &[DiffFile]) {
        if let Self::Line(line) = self {
            line.find_again(files);
        }
    }

    /// Where it is between the code. Null when it is about everything or a page.
    pub fn annotation(
        &self,
        id: ElementId,
        place_on_page: impl Fn(&DiffLinePosition) -> Option<DiffLinePosition>,
    ) -> Option<DiffAnnotation> {
        match self {
            Self::Everything | Self::Page(_) => None,
            Self::File(path) => Some(DiffAnnotation::file(id, path.clone())),
            Self::Line(line) => Some(line.annotation(id, place_on_page)),
        }
    }
}

/// The line a comment is about, wherever edits move it.
#[derive(Clone)]
pub struct CommentedLine {
    /// The last line, for a comment on several.
    pub position: DiffLinePosition,
    lines_above: usize,
    code: SharedString,
    /// The line is not among the changes, so the comment moves to the top of the file.
    is_lost: bool,
}

impl From<&CommentPlace> for CommentedLine {
    fn from(place: &CommentPlace) -> Self {
        Self {
            position: DiffLinePosition::new(place.path.clone(), diff_side(place.side), place.line),
            lines_above: place.lines_above,
            code: place.code.clone().into(),
            is_lost: false,
        }
    }
}

impl CommentedLine {
    pub(super) fn place(&self) -> CommentPlace {
        CommentPlace {
            path: self.position.path().to_string(),
            side: match self.position.side() {
                DiffSide::Original => Side::Old,
                DiffSide::Modified => Side::New,
            },
            line: self.position.line(),
            lines_above: self.lines_above,
            code: self.code.to_string(),
        }
    }

    pub(super) fn at(position: DiffLinePosition, files: &[DiffFile]) -> Self {
        let code = files
            .iter()
            .filter(|file| file.path() == position.path())
            .flat_map(DiffFile::source_lines)
            .find(|(line, _)| *line == position)
            .map(|(_, code)| code.clone())
            .unwrap_or_default();
        Self {
            position,
            lines_above: 0,
            code,
            is_lost: false,
        }
    }

    /// The lines from `first` belong to it as well, when they are in the same version of the file.
    pub(super) fn starting_at(mut self, first: &DiffLinePosition) -> Self {
        if first.path() == self.position.path() && first.side() == self.position.side() {
            self.lines_above = self.position.line().saturating_sub(first.line());
        }
        self
    }

    /// Finds the line after an edit, also when the edit changed that very line.
    pub(super) fn follow_code(&mut self, before: &[DiffFile], now: &[DiffFile]) {
        let old_lines = self.lines_in(before);
        let new_lines = self.lines_in(now);
        let old_index = old_lines
            .iter()
            .position(|(line, _)| *line == self.position.line());
        let Some(old_index) = old_index else {
            self.find_again(now);
            return;
        };

        let texts = |lines: &[(usize, SharedString)]| -> Vec<SharedString> {
            lines.iter().map(|(_, code)| code.clone()).collect()
        };
        let steps =
            capture_diff_slices(Algorithm::Patience, &texts(&old_lines), &texts(&new_lines));
        let new_index = steps
            .iter()
            .find(|step| step.old_range().contains(&old_index))
            .map_or(0, |step| {
                let offset = old_index - step.old_range().start;
                let new_range = step.new_range();
                // Fewer lines came back, or none: the closest one that is left.
                (new_range.start + offset).min(new_range.end.max(new_range.start + 1) - 1)
            })
            .min(new_lines.len().saturating_sub(1));
        self.move_to(new_lines.get(new_index).map(|(line, _)| *line));
    }

    pub(super) fn has_its_code(&self, files: &[DiffFile]) -> bool {
        let mut lines = self.lines_in(files).into_iter();
        lines.any(|(line, code)| line == self.position.line() && code == self.code)
    }

    pub(super) fn find_again(&mut self, files: &[DiffFile]) {
        let lines = self.lines_in(files);
        let own_line = self.position.line();
        let nearest_with_same_code = lines
            .iter()
            .filter(|(_, code)| *code == self.code)
            .map(|(line, _)| *line)
            .min_by_key(|line| line.abs_diff(own_line));
        let is_shown = lines.iter().any(|(line, _)| *line == own_line);
        self.move_to(nearest_with_same_code.or(is_shown.then_some(own_line)));
    }

    fn move_to(&mut self, line: Option<usize>) {
        self.is_lost = line.is_none();
        if let Some(line) = line {
            self.position =
                DiffLinePosition::new(self.position.path().clone(), self.position.side(), line);
        }
    }

    pub(super) fn lines_in(&self, files: &[DiffFile]) -> Vec<(usize, SharedString)> {
        files
            .iter()
            .filter(|file| file.path() == self.position.path())
            .flat_map(DiffFile::source_lines)
            .filter(|(line, _)| line.side() == self.position.side())
            .map(|(line, code)| (line.line(), code.clone()))
            .collect()
    }

    pub(super) fn first_line(&self) -> usize {
        self.position.line().saturating_sub(self.lines_above)
    }

    /// Null when the line is not among the changes.
    pub(super) fn shown_position(&self) -> Option<&DiffLinePosition> {
        (!self.is_lost).then_some(&self.position)
    }

    /// A comment without a place on the page is at the top of its file.
    pub(super) fn annotation(
        &self,
        id: ElementId,
        place_on_page: impl Fn(&DiffLinePosition) -> Option<DiffLinePosition>,
    ) -> DiffAnnotation {
        match self.shown_position().and_then(place_on_page) {
            Some(place) => DiffAnnotation::line(id, place),
            None => DiffAnnotation::file(id, self.position.path().clone()),
        }
    }
}

/// Where a line is after an edit. Null when nothing of its file is left.
pub fn follow_line(
    line: &DiffLinePosition,
    before: &[DiffFile],
    now: &[DiffFile],
) -> Option<DiffLinePosition> {
    let mut followed = CommentedLine::at(line.clone(), before);
    followed.follow_code(before, now);
    (!followed.is_lost).then_some(followed.position)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_without_a_place_on_the_page_goes_to_the_top_of_its_file() {
        let on = |side| CommentedLine {
            position: DiffLinePosition::new("a", side, 2),
            lines_above: 0,
            code: "two".into(),
            is_lost: false,
        };
        let only_new =
            |line: &DiffLinePosition| (line.side() == DiffSide::Modified).then(|| line.clone());
        let line_of = |side| {
            let annotation = on(side).annotation("id".into(), only_new);
            annotation.position().map(DiffLinePosition::line)
        };

        assert_eq!(line_of(DiffSide::Original), None);
        assert_eq!(line_of(DiffSide::Modified), Some(2));
    }

    #[test]
    fn a_comment_on_several_lines_starts_on_the_same_side() {
        let line = |side, number| DiffLinePosition::new("a", side, number);
        let starting_at = |first| {
            let last = CommentedLine::at(line(DiffSide::Modified, 5), &[]);
            last.starting_at(&first).place().lines_above
        };

        assert_eq!(starting_at(line(DiffSide::Modified, 3)), 2);
        assert_eq!(starting_at(line(DiffSide::Original, 3)), 0);
    }

    #[test]
    fn a_comment_moves_along_with_its_line() {
        assert_eq!(
            line_after("one\n+two\n+three", 3, "one\n+new\n+two\n+three"),
            Some(4)
        );
        assert_eq!(line_after("one\n+two\n+three", 3, "one\n+three"), Some(2));
    }

    #[test]
    fn a_comment_stays_in_place_when_its_line_changes() {
        assert_eq!(
            line_after("one\n+two\n three", 2, "one\n+changed\n three"),
            Some(2)
        );
        // Also with a line added above, and the old text somewhere else.
        assert_eq!(
            line_after(
                "one\n+two\n three\n four",
                2,
                "+top\n one\n+changed\n three\n four\n+two"
            ),
            Some(3)
        );
    }

    #[test]
    fn a_comment_goes_to_the_next_line_when_its_line_is_deleted() {
        assert_eq!(
            line_after("one\n+two\n three", 2, "one\n+new\n three"),
            Some(2)
        );
        assert_eq!(
            line_after("one\n+two\n+more\n three", 2, "one\n+more\n three"),
            Some(2)
        );
        assert_eq!(line_after("one\n+two", 2, "one"), Some(1));
    }

    #[test]
    fn a_comment_survives_the_file_leaving_the_changes() {
        let shown = files("one\n+two\n+three");
        let mut line = CommentedLine::at(position(3), &shown);

        line.follow_code(&shown, &[]);
        assert_eq!(line.annotation("id".into(), as_it_is).position(), None);

        line.follow_code(&[], &files("one\n+new\n+two\n+three"));
        assert_eq!(
            line.annotation("id".into(), as_it_is).position(),
            Some(&position(4))
        );
    }

    #[test]
    fn after_a_restart_a_changed_line_is_found_by_its_number() {
        let mut line = CommentedLine::at(position(2), &files("one\n+two"));

        line.find_again(&files("one\n+changed"));

        assert_eq!(
            line.annotation("id".into(), as_it_is).position(),
            Some(&position(2))
        );
    }

    /// Where a comment on a line of the new code ends up. Null when it is at the top of the file.
    fn line_after(before: &str, line: usize, now: &str) -> Option<usize> {
        let before = files(before);
        let mut commented = CommentedLine::at(position(line), &before);
        commented.follow_code(&before, &files(now));
        commented
            .annotation("id".into(), as_it_is)
            .position()
            .map(DiffLinePosition::line)
    }

    fn as_it_is(line: &DiffLinePosition) -> Option<DiffLinePosition> {
        Some(line.clone())
    }

    fn position(line: usize) -> DiffLinePosition {
        DiffLinePosition::new("a.txt", DiffSide::Modified, line)
    }

    /// Lines start with a plus when they are added.
    fn files(code: &str) -> Vec<DiffFile> {
        let lines: Vec<String> = code
            .lines()
            .map(|line| match line.strip_prefix(['+', ' ']) {
                Some(_) => line.to_owned(),
                None => format!(" {line}"),
            })
            .collect();
        let old = lines.iter().filter(|line| !line.starts_with('+')).count();
        DiffFile::parse(&format!(
            "--- a/a.txt\n+++ b/a.txt\n@@ -1,{old} +1,{} @@\n{}\n",
            lines.len(),
            lines.join("\n")
        ))
        .unwrap()
    }
}
