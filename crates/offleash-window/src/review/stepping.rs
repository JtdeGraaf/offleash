//! Goes from one change to the next, through all groups.

use gpui_kit::component::diff::{DiffLinePosition, DiffSide, DiffState};
use gpui_kit::{App, Context, SharedString, Window};
use offleash_core::changes::FileChange;

use crate::jump::{diff_side, jump_to_line};
use crate::review::groups::Page;
use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;

/// The change the reader stepped to.
pub(super) struct CurrentChange {
    pub(super) line: DiffLinePosition,
    /// What was at the top of the screen then, to notice that the reader moved on. Null until it is drawn.
    top: Option<TopOfScreen>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

/// The start of a change on a page.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stop {
    line: DiffLinePosition,
    /// The file on the page and the line in its new code, which put all stops in order.
    order: (usize, usize),
}

/// Where the reader is.
#[derive(Clone, Copy)]
enum Start {
    /// At a change, so stepping leaves it.
    At((usize, usize)),
    /// Anywhere else. A change that starts at the top of the screen is the next one.
    Elsewhere(TopOfScreen),
}

/// The file and the line of the first new and the first old code on screen. Inside a long piece of removed code, only
/// the old line tells how far the reader is.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TopOfScreen {
    pub(super) new: (usize, usize),
    pub(super) old: (usize, usize),
}

impl TopOfScreen {
    pub(super) fn find(diff: &DiffState) -> Self {
        let place_of = |side| {
            let top = diff.top_visible_line(side)?;
            let mut files = diff.files().iter();
            let file = files.position(|file| file.path() == top.path())?;
            Some((file, top.line()))
        };
        Self {
            new: place_of(DiffSide::Modified).unwrap_or_default(),
            old: place_of(DiffSide::Original).unwrap_or_default(),
        }
    }

    /// The same place when this many files come before those of the page.
    pub(super) fn after(self, files: usize) -> Self {
        let shift = |(file, line)| (files + file, line);
        Self {
            new: shift(self.new),
            old: shift(self.old),
        }
    }

    pub(super) fn is_below(&self, file: usize, line: &DiffLinePosition) -> bool {
        match line.side() {
            DiffSide::Original => (file, line.line()) < self.old,
            DiffSide::Modified => (file, line.line()) < self.new,
        }
    }

    fn is_below_stop(&self, stop: &Stop) -> bool {
        stop.order < self.new || self.is_below(stop.order.0, &stop.line)
    }
}

impl LiveChanges {
    /// The changes on the page. Folded files need no attention.
    fn stops(&self, diff: &DiffState) -> Vec<Stop> {
        diff.files()
            .iter()
            .map(|file| file.path())
            .enumerate()
            .filter(|(_, path)| !diff.is_file_collapsed(path))
            .filter_map(|(number, path)| Some((number, self.change_on_page(path)?)))
            .flat_map(|(number, change)| {
                let declared = self.index.declared_lines(&change.path);
                let stops = stops_in(number, change, &declared, self.settings.lines_between_stops);
                let has_preview = self.previewed_paths.contains(&change.path);
                if stops.is_empty() && has_preview {
                    return vec![at_whole_file(number, &change.path)];
                }
                stops
            })
            .collect()
    }

    pub(super) fn change_on_page(&self, path: &str) -> Option<&FileChange> {
        self.only_new_on_page(path)
            .or_else(|| self.find_shown_change(path))
    }

    /// The closest group in this direction with something to step to.
    fn group_to_step_to(&self, step: Step) -> Option<usize> {
        let has_stops = |number: &usize| {
            let mut files = self.listed_groups[*number].files.iter();
            files.any(|file| {
                let change = self.find_shown_change(&file.path);
                !file.is_reviewed()
                    && !file.is_generated
                    && change.is_some_and(|change| {
                        let has_preview = self.previewed_paths.contains(&change.path);
                        has_preview || !change.change_starts().is_empty()
                    })
            })
        };
        let count = self.listed_groups.len();
        match (&self.page, step) {
            (Page::Group(shown), Step::Next) => (shown.number + 1..count).find(has_stops),
            (Page::Group(shown), Step::Previous) => (0..shown.number).rev().find(has_stops),
            (Page::Overview | Page::WebPages, Step::Next) => (0..count).find(has_stops),
            (Page::Overview | Page::WebPages, Step::Previous)
            | (Page::AllChanges | Page::SinceComments(_), _) => None,
        }
    }
}

impl LoadedReview {
    /// After the last change of a group comes the first of the next group.
    pub(super) fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(line) = self.find_stop(step, cx) {
            self.stop_at(line, window, cx);
            return;
        }
        let live = &self.live;
        let Some(number) = live.group_to_step_to(step) else {
            return;
        };
        self.show_group(number, cx);
        let live = &self.live;
        let stops = live
            .shown_diff()
            .map(|diff| live.stops(diff.read(cx)))
            .unwrap_or_default();
        let stop = match step {
            Step::Next => stops.first(),
            Step::Previous => stops.last(),
        };
        if let Some(stop) = stop {
            self.stop_at(stop.line.clone(), window, cx);
        }
    }

    /// Null when there is no change left on this page.
    fn find_stop(&self, step: Step, cx: &App) -> Option<DiffLinePosition> {
        let live = &self.live;
        let diff = live.shown_diff()?.read(cx);
        let stops = live.stops(diff);
        let current = self.shown_change(diff);
        let at = current.and_then(|line| stops.iter().find(|stop| stop.line == *line));
        let start = match at {
            Some(stop) => Start::At(stop.order),
            None => Start::Elsewhere(TopOfScreen::find(diff)),
        };
        find_next(&stops, start, step).map(|stop| stop.line.clone())
    }

    /// The change the reader stepped to. Null after moving on from it.
    pub(super) fn shown_change(&self, diff: &DiffState) -> Option<&DiffLinePosition> {
        let current = self.current_change.as_ref()?;
        let has_moved = current
            .top
            .is_some_and(|top| top != TopOfScreen::find(diff));
        (!has_moved).then_some(&current.line)
    }

    /// The change the reader stepped to, or else the first line on screen.
    pub(super) fn shown_line(&self, diff: &DiffState) -> Option<DiffLinePosition> {
        let change = self.shown_change(diff).cloned();
        change.or_else(|| self.find_first_line_on_screen(diff))
    }

    fn find_first_line_on_screen(&self, diff: &DiffState) -> Option<DiffLinePosition> {
        let old = diff.top_visible_line(DiffSide::Original);
        let Some(new) = diff.top_visible_line(DiffSide::Modified) else {
            return old;
        };
        let top = TopOfScreen::find(diff);
        let change = self.live.change_on_page(new.path());
        let last = change.and_then(FileChange::last_new_line);
        // Without new code on screen, such as in a deleted file, it is the last new line above it.
        let is_above = top.old.0 > top.new.0 && last.is_some_and(|last| new.line() >= last);
        if is_above { old } else { Some(new) }
    }

    fn stop_at(&mut self, line: DiffLinePosition, window: &mut Window, cx: &mut Context<Self>) {
        self.pause_following(cx);
        self.large = None;
        let live = &self.live;
        let Some(diff) = live.shown_diff() else {
            return;
        };
        // More lines would unfold the code above the change.
        let lines_above = live
            .settings
            .lines_above_edit
            .min(live.settings.lines_around_change);
        diff.update(cx, |diff, cx| {
            if diff.has_line(&line) {
                jump_to_line(diff, &line, lines_above, cx);
            } else {
                diff.scroll_to_file(line.path(), cx);
            }
        });
        self.stand_at(line, window, cx);
    }

    /// Alt+C and F4 are about this line until the reader scrolls.
    pub(super) fn stand_at(
        &mut self,
        line: DiffLinePosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.current_change = Some(CurrentChange { line, top: None });
        // The next frame starts before the code is drawn at its new place, the one after that has it.
        cx.on_next_frame(window, |_, window, cx| {
            cx.on_next_frame(window, |review, _, cx| review.remember_top(cx));
        });
        cx.notify();
    }

    pub(super) fn comment_on_everything(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.comments.update(cx, |comments, cx| {
            comments.start_on_everything(window, cx);
        });
    }

    pub(super) fn comment_on_file(
        &mut self,
        path: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(diff) = self.live.shown_diff() {
            // The text field is under the name of the file.
            diff.update(cx, |diff, cx| diff.set_file_collapsed(&path, false, cx));
        }
        self.comments.update(cx, |comments, cx| {
            comments.start_on_file(path, window, cx);
        });
    }

    /// Starts a comment on the change the reader stepped to, or else on the first line on screen. On the start page it is
    /// about everything.
    pub(super) fn comment_on_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live = &self.live;
        let Some(diff) = live.shown_diff().map(|diff| diff.read(cx)) else {
            if !live.changes.files().is_empty() {
                self.comment_on_everything(window, cx);
            }
            return;
        };
        let files = diff.files().to_vec();
        let selected = diff.selected_lines().map(|lines| {
            let position = |side, line| DiffLinePosition::new(lines.path().clone(), side, line);
            let first = position(lines.side(), lines.start());
            (first, position(lines.end_side(), lines.end()))
        });
        let shown = || self.shown_line(diff).map(|line| (line.clone(), line));
        let Some((first, last)) = selected.or_else(shown) else {
            return;
        };
        if !diff.has_line(&last) {
            let path = last.path().clone();
            self.comments.update(cx, |comments, cx| {
                comments.start_on_file(path, window, cx);
            });
            return;
        }
        let (first, last) = (self.as_new_line(first), self.as_new_line(last));
        self.comments.update(cx, |comments, cx| {
            comments.start_on_lines(&first, last, &files, window, cx);
        });
    }

    fn remember_top(&mut self, cx: &App) {
        let live = &self.live;
        let top = live
            .shown_diff()
            .map(|diff| TopOfScreen::find(diff.read(cx)));
        if let Some(current) = &mut self.current_change {
            current.top = top;
        }
    }
}

fn stops_in(
    file: usize,
    change: &FileChange,
    declared: &[usize],
    lines_between: usize,
) -> Vec<Stop> {
    let starts = change.places_to_stop(declared, lines_between).into_iter();
    let stops = starts.map(|start| {
        let side = diff_side(start.side);
        Stop {
            line: DiffLinePosition::new(change.path.clone(), side, start.line),
            order: (file, start.new_line),
        }
    });
    stops.collect()
}

/// For a file without lines, such as a picture.
fn at_whole_file(file: usize, path: &str) -> Stop {
    Stop {
        line: DiffLinePosition::new(path.to_owned(), DiffSide::Modified, 1),
        order: (file, 0),
    }
}

fn find_next(stops: &[Stop], start: Start, step: Step) -> Option<&Stop> {
    match (step, start) {
        (Step::Next, Start::At(place)) => stops.iter().find(|stop| stop.order > place),
        (Step::Previous, Start::At(place)) => stops.iter().rfind(|stop| stop.order < place),
        (Step::Next, Start::Elsewhere(top)) => stops.iter().find(|stop| !top.is_below_stop(stop)),
        (Step::Previous, Start::Elsewhere(top)) => {
            stops.iter().rfind(|stop| top.is_below_stop(stop))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_through_the_changes_of_all_files_on_a_page() {
        let stops: Vec<Stop> = [change("a", "@@ -1,3 +1,3 @@\n one\n-two\n+2\n three\n+4\n")]
            .iter()
            .chain([&change("b", "@@ -1 +1 @@\n-one\n+1\n")])
            .enumerate()
            .flat_map(|(number, change)| stops_in(number, change, &[], 1))
            .collect();
        let step = |start, step| {
            let stop = find_next(&stops, start, step)?;
            Some((stop.line.path().to_string(), stop.line.line()))
        };
        let at = |path: &str, line| Some((path.to_owned(), line));

        let top = |new, old| Start::Elsewhere(TopOfScreen { new, old });

        assert_eq!(step(top((0, 1), (0, 1)), Step::Next), at("a", 2));
        assert_eq!(step(top((0, 2), (0, 2)), Step::Next), at("a", 2));
        // Past the start of the removed code, with the new code still to come.
        assert_eq!(step(top((0, 1), (0, 3)), Step::Next), at("a", 4));
        assert_eq!(step(top((0, 1), (0, 3)), Step::Previous), at("a", 2));
        assert_eq!(step(top((1, 1), (0, 3)), Step::Next), at("b", 1));
        assert_eq!(step(Start::At((0, 2)), Step::Next), at("a", 4));
        assert_eq!(step(Start::At((0, 4)), Step::Next), at("b", 1));
        assert_eq!(step(Start::At((1, 1)), Step::Next), None);
        assert_eq!(step(Start::At((1, 1)), Step::Previous), at("a", 4));
        assert_eq!(step(Start::At((0, 2)), Step::Previous), None);
    }

    fn change(path: &str, patch: &str) -> FileChange {
        FileChange {
            path: path.to_owned(),
            patch: patch.to_owned(),
            changed_at: None,
            is_generated: false,
        }
    }
}
