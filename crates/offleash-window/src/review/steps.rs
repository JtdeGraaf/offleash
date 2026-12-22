use gpui_kit::component::diff::{DiffFile, DiffLinePosition, DiffParseError, DiffSide, DiffState};
use gpui_kit::{AppContext as _, Context, Entity};
use offleash_core::changes::FileChange;
use offleash_core::flow::{Flow, Step};
use offleash_core::reviewed::ReviewState;
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::review::live::{LiveChanges, diff_mode, jump_to_line, read_diff_file};
use crate::review::{Content, Review};
use crate::side_panel::ListedPart;

/// One thing to review: a step in the flow, or a file without a place in it.
pub(super) struct ReviewPart {
    /// What a reviewed mark is about. Its path is the part's own name, not always a file.
    marked: FileChange,
    /// Null for a file that is not in the flow.
    pub(super) step: Option<Step>,
    files: Vec<DiffFile>,
}

/// The part that is on screen instead of all changes.
pub(super) struct ShownPart {
    pub(super) number: usize,
    pub(super) diff: Entity<DiffState>,
}

impl ReviewPart {
    pub(super) fn all_in(flow: Flow) -> Result<Vec<Self>, DiffParseError> {
        let steps = flow.steps.into_iter().map(Self::from_step);
        let rest = flow.rest.into_iter().map(|change| {
            Ok(Self {
                files: vec![read_diff_file(&change)?],
                marked: change,
                step: None,
            })
        });
        steps.chain(rest).collect()
    }

    fn from_step(step: Step) -> Result<Self, DiffParseError> {
        let patch: String = step.parts.iter().map(|part| part.patch.as_str()).collect();
        Ok(Self {
            files: step
                .parts
                .iter()
                .map(read_diff_file)
                .collect::<Result<_, _>>()?,
            marked: FileChange {
                path: format!("{}#{}", step.place.path, step.name),
                patch,
                changed_at: None,
                is_generated: false,
            },
            step: Some(step),
        })
    }

    /// The same part after an edit has the same name.
    pub(super) fn name(&self) -> &str {
        &self.marked.path
    }

    fn has_line(&self, position: &DiffLinePosition) -> bool {
        self.files
            .iter()
            .filter(|file| file.path() == position.path())
            .flat_map(DiffFile::source_lines)
            .any(|(line, _)| line == *position)
    }

    fn list(&self, state: ReviewState) -> ListedPart {
        let path = self
            .step
            .as_ref()
            .map_or(&self.marked.path, |step| &step.place.path);
        let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
        ListedPart {
            title: self
                .step
                .as_ref()
                .map_or(file, |step| step.name.as_str())
                .to_owned()
                .into(),
            place: if self.step.is_some() { file } else { folder }
                .to_owned()
                .into(),
            depth: self.step.as_ref().map_or(0, |step| step.depth),
            is_step: self.step.is_some(),
            lacks_test: self.step.as_ref().is_some_and(|step| !step.has_test),
            callers_outside: self.step.as_ref().map_or(0, |step| step.callers_outside),
            state,
        }
    }
}

impl LiveChanges {
    /// The changes on screen: one part, or all of them.
    pub(super) fn shown_diff(&self) -> &Entity<DiffState> {
        self.shown_part
            .as_ref()
            .map_or(&self.diff, |shown| &shown.diff)
    }

    pub(super) fn state_of_part(&self, number: usize) -> ReviewState {
        self.reviewed.state_of(&self.parts[number].marked)
    }

    pub(super) fn list_parts(&self) -> Vec<ListedPart> {
        self.parts
            .iter()
            .enumerate()
            .map(|(number, part)| part.list(self.state_of_part(number)))
            .collect()
    }

    pub(super) fn shows_part(&self, number: usize) -> bool {
        self.shown_part
            .as_ref()
            .is_some_and(|shown| shown.number == number)
    }

    /// Takes over the parts after an edit, and keeps showing the same one if it still exists.
    pub(super) fn replace_parts(&mut self, parts: Vec<ReviewPart>, cx: &mut Context<Review>) {
        let before = std::mem::replace(&mut self.parts, parts);
        let Some(shown) = &mut self.shown_part else {
            return;
        };
        let part_before = &before[shown.number].marked;
        let number = self
            .parts
            .iter()
            .position(|part| part.name() == part_before.path);
        let Some(number) = number else {
            self.shown_part = None;
            return;
        };
        shown.number = number;
        if self.parts[number].marked.patch == part_before.patch {
            return;
        }
        let files = self.parts[number].files.clone();
        shown.diff.update(cx, |diff, cx| {
            let place = diff.top_visible_line(DiffSide::Modified);
            diff.set_files(files, cx);
            if let Some(place) = place {
                diff.scroll_to_line(place, cx);
            }
        });
    }
}

impl Review {
    pub(super) fn show_part(&mut self, number: usize, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        self.open_part(number, cx);
    }

    /// Without a place to come back to, for going back itself.
    pub(super) fn open_part(&mut self, number: usize, cx: &mut Context<Self>) {
        let Content::Changes(live) = &mut self.content else {
            return;
        };
        if !live.shows_part(number) {
            let files = live.parts[number].files.clone();
            let mode = diff_mode(live.settings.side_by_side);
            live.shown_part = Some(ShownPart {
                number,
                diff: cx.new(|cx| DiffState::new(files, cx).with_mode(mode)),
            });
        }
        live.list_changes(cx);
        self.peek = None;
        self.link = None;
        self.pause_following(cx);
        cx.notify();
    }

    pub(super) fn show_all_changes(&mut self, cx: &mut Context<Self>) {
        let Content::Changes(live) = &mut self.content else {
            return;
        };
        if live.shown_part.take().is_some() {
            live.list_changes(cx);
            self.link = None;
            cx.notify();
        }
    }

    pub(super) fn show_next_part(&mut self, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let next = live.shown_part.as_ref().map_or(0, |shown| shown.number + 1);
        if next < live.parts.len() {
            self.show_part(next, cx);
        }
    }

    pub(super) fn show_previous_part(&mut self, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let number = live.shown_part.as_ref().map_or(0, |shown| shown.number);
        if number > 0 {
            self.show_part(number - 1, cx);
        }
    }

    pub(super) fn toggle_part_reviewed(&mut self, number: usize, cx: &mut Context<Self>) {
        let Content::Changes(live) = &mut self.content else {
            return;
        };
        let state = live.state_of_part(number);
        let marked = &live.parts[number].marked;
        let result = match state {
            ReviewState::Reviewed => live.reviewed.unmark(&marked.path),
            ReviewState::ToReview | ReviewState::ChangedSince => live.reviewed.mark(marked),
        };
        if let Err(error) = result {
            self.notice = Some(
                t!("review.not_marked", reason = error.text())
                    .to_string()
                    .into(),
            );
        }
        live.list_changes(cx);
        cx.notify();
    }

    /// Marks the part on screen and goes to the next one that still needs a look.
    pub(super) fn finish_part(&mut self, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let Some(number) = live.shown_part.as_ref().map(|shown| shown.number) else {
            return;
        };
        if live.state_of_part(number) != ReviewState::Reviewed {
            self.toggle_part_reviewed(number, cx);
        }
        let Content::Changes(live) = &self.content else {
            return;
        };
        let count = live.parts.len();
        let next = (1..count)
            .map(|distance| (number + distance) % count)
            .find(|&next| live.state_of_part(next) != ReviewState::Reviewed);
        if let Some(next) = next {
            self.show_part(next, cx);
        }
    }

    /// Goes to a line in the part it belongs to. False when it is in none.
    pub(super) fn show_line_in_parts(
        &mut self,
        position: &DiffLinePosition,
        cx: &mut Context<Self>,
    ) -> bool {
        let Content::Changes(live) = &self.content else {
            return false;
        };
        let is_elsewhere = |number: &usize| !live.shows_part(*number);
        // The part on screen first: a test can be in more than one.
        let mut numbers: Vec<usize> = (0..live.parts.len()).collect();
        numbers.sort_by_key(is_elsewhere);
        let Some(number) = numbers
            .into_iter()
            .find(|&number| live.parts[number].has_line(position))
        else {
            return false;
        };
        self.open_part(number, cx);
        if let Content::Changes(live) = &self.content {
            let lines_above = live.settings.lines_above_edit;
            live.shown_diff().clone().update(cx, |diff, cx| {
                jump_to_line(diff, position, lines_above, cx);
            });
        }
        true
    }
}
