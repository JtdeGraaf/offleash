use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{
    Diff, DiffAnnotation, DiffFile, DiffLinePosition, DiffSide, DiffState,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, SharedString, Styled as _, Subscription, Task,
    Window, div,
};
use offleash_core::comments::{
    Comment, CommentError, CommentPlace, CommentStore, Side, WorktreeKey,
};
use offleash_core::git::read_git;
use rust_i18n::t;
use similar::{Algorithm, capture_diff_slices};

const DRAFT_ID: &str = "draft";
const SAVED_ID: &str = "comment";

/// The comments on the worktree of a review.
#[derive(Default)]
pub struct Comments {
    /// Null until the review is loaded.
    saved_in: Option<SavedIn>,
    saved: Vec<SavedComment>,
    draft: Option<Draft>,
    /// The changes as they are now, to find the lines in.
    files: Vec<DiffFile>,
    problem: Option<SharedString>,
    refreshing: Option<Task<()>>,
}

/// Where the comments of this worktree are kept.
pub struct SavedIn {
    pub store: CommentStore,
    pub worktree: WorktreeKey,
    pub root: PathBuf,
}

struct SavedComment {
    comment: Comment,
    line: CommentedLine,
}

#[derive(Clone)]
struct CommentedLine {
    position: DiffLinePosition,
    code: SharedString,
    /// The line is not among the changes, so the comment moves to the top of the file.
    is_lost: bool,
}

struct Draft {
    line: CommentedLine,
    input: Entity<InputState>,
    _enter: Subscription,
}

impl Comments {
    /// Reads the comments, and again whenever an agent changed something.
    pub fn connect(
        &mut self,
        saved_in: SavedIn,
        files: Vec<DiffFile>,
        refresh_time: Duration,
        cx: &mut Context<Self>,
    ) {
        let mut known_version = saved_in.store.version().ok();
        self.saved_in = Some(saved_in);
        self.files = files;
        self.read_again(cx);
        self.refreshing = Some(cx.spawn(async move |comments, cx| {
            loop {
                cx.background_executor().timer(refresh_time).await;
                let updated = comments.update(cx, |comments, cx| {
                    let version = comments
                        .saved_in
                        .as_ref()
                        .and_then(|saved_in| saved_in.store.version().ok());
                    if version != known_version {
                        known_version = version;
                        comments.read_again(cx);
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
        }));
    }

    /// Whether there is text that isn't saved yet.
    pub fn is_writing(&self, cx: &App) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|draft| !draft.input.read(cx).value().trim().is_empty())
    }

    /// Why comments could not be read or saved the last time.
    pub fn problem(&self) -> Option<&SharedString> {
        self.problem.as_ref()
    }

    fn read_again(&mut self, cx: &mut Context<Self>) {
        let Some(SavedIn {
            store, worktree, ..
        }) = &self.saved_in
        else {
            return;
        };
        match store.read(worktree) {
            Ok(comments) => {
                self.problem = None;
                let shown = std::mem::take(&mut self.saved);
                self.saved = comments.into_iter().map(SavedComment::from).collect();
                self.move_lines(|saved, files| {
                    // A comment that is already on screen stays where it is.
                    match shown.iter().find(|one| one.comment.id == saved.comment.id) {
                        Some(shown) => saved.line = shown.line.clone(),
                        None => saved.line.find_again(files),
                    }
                });
            }
            Err(error) => {
                let text = t!("comment.not_read", reason = error).to_string();
                self.problem = Some(text.into());
            }
        }
        cx.notify();
    }

    /// Shows the comments between the lines, with a button on each line to add one.
    pub fn show_in(
        comments: &Entity<Self>,
        diff: Diff,
        state: &Entity<DiffState>,
        cx: &App,
    ) -> Diff {
        let state = state.clone();
        let started = comments.clone();
        let shown = comments.clone();
        diff.annotations(comments.read(cx).places())
            .on_add_annotation(move |range, window, cx| {
                let position =
                    DiffLinePosition::new(range.path().clone(), range.end_side(), range.end());
                let line = CommentedLine::at(position, state.read(cx).files());
                started.update(cx, |comments, cx| comments.start(line, window, cx));
            })
            .render_annotation(move |annotation, _, cx| {
                shown.update(cx, |comments, cx| comments.show(annotation.id(), cx))
            })
    }

    fn places(&self) -> Vec<DiffAnnotation> {
        let saved = self
            .saved
            .iter()
            .enumerate()
            .map(|(number, comment)| comment.line.annotation((SAVED_ID, number).into()));
        let draft = self
            .draft
            .iter()
            .map(|draft| draft.line.annotation(DRAFT_ID.into()));
        saved.chain(draft).collect()
    }

    /// Keeps comments with their code after edits above it.
    pub fn follow_code(&mut self, files: Vec<DiffFile>) {
        let before = std::mem::replace(&mut self.files, files);
        if let Some(draft) = &mut self.draft {
            draft.line.follow_code(&before, &self.files);
        }
        self.move_lines(|saved, files| saved.line.follow_code(&before, files));
    }

    fn move_lines(&mut self, find: impl Fn(&mut SavedComment, &[DiffFile])) {
        for saved in &mut self.saved {
            let line_before = saved.comment.place.line;
            find(saved, &self.files);
            let line = saved.line.position.line();
            if line == line_before {
                continue;
            }
            // An agent has to hear the line as it is now. If this fails, it still has the code.
            if let Some(saved_in) = &self.saved_in
                && saved_in.store.move_to_line(saved.comment.id, line).is_ok()
            {
                saved.comment.place.line = line;
            }
        }
    }

    fn start(&mut self, line: CommentedLine, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.draft {
            // Text that was already typed moves along to the new line.
            draft.line = line;
            draft.input.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }

        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("comment.placeholder").to_string())
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let enter = cx.subscribe(&input, |comments, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                comments.save(cx);
            }
        });
        self.draft = Some(Draft {
            line,
            input,
            _enter: enter,
        });
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let (Some(draft), Some(saved_in)) = (&self.draft, &self.saved_in) else {
            return;
        };
        let text = draft.input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }

        // A new repository has no commit yet.
        let commit = read_git(&saved_in.root, &["rev-parse", "--verify", "HEAD"])
            .map(|commit| commit.trim_end().to_owned())
            .unwrap_or_default();
        let place = draft.line.place();
        match saved_in
            .store
            .add(&saved_in.worktree, &commit, &place, &text)
        {
            Ok(()) => {
                self.draft = None;
                self.read_again(cx);
            }
            Err(error) => {
                self.problem = Some(t!("comment.not_saved", reason = error).to_string().into());
                cx.notify();
            }
        }
    }

    fn change(
        &mut self,
        change: impl FnOnce(&CommentStore) -> Result<(), CommentError>,
        cx: &mut Context<Self>,
    ) {
        let Some(saved_in) = &self.saved_in else {
            return;
        };
        match change(&saved_in.store) {
            Ok(()) => self.read_again(cx),
            Err(error) => {
                self.problem = Some(t!("comment.not_saved", reason = error).to_string().into());
                cx.notify();
            }
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.draft = None;
        cx.notify();
    }

    fn show(&self, id: &ElementId, cx: &Context<Self>) -> AnyElement {
        let content = match (id, &self.draft) {
            (ElementId::NamedInteger(_, number), _) => {
                show_saved(&self.saved[*number as usize].comment, cx)
            }
            (_, Some(draft)) => self.show_draft(draft, cx),
            (_, None) => return div().into_any_element(),
        };
        div()
            .mx_4()
            .my_2()
            .p_3()
            .rounded(cx.theme().radius_lg)
            .bg(cx.theme().muted)
            .font_family(cx.theme().font_family.clone())
            .text_size(cx.theme().font_size)
            .child(content)
            .into_any_element()
    }

    fn show_draft(&self, draft: &Draft, cx: &Context<Self>) -> AnyElement {
        let save = Button::new("save-comment")
            .primary()
            .small()
            .label(t!("comment.save").to_string())
            .on_click(cx.listener(|comments, _, _, cx| comments.save(cx)));
        let cancel = Button::new("cancel-comment")
            .ghost()
            .small()
            .label(t!("comment.cancel").to_string())
            .on_click(cx.listener(|comments, _, _, cx| comments.cancel(cx)));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .on_key_down(cx.listener(|comments, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    comments.cancel(cx);
                }
            }))
            .child(Input::new(&draft.input))
            .child(div().flex().gap_2().child(save).child(cancel))
            .into_any_element()
    }
}

fn show_saved(comment: &Comment, cx: &Context<Comments>) -> AnyElement {
    let id = comment.id;
    let number = id as usize;
    let status = match &comment.answer {
        Some(answer) => t!("comment.handled", answer = answer),
        None if comment.is_sent => t!("comment.seen"),
        None => t!("comment.not_seen"),
    };
    let close = Button::new(("close-comment", number))
        .ghost()
        .small()
        .label(t!("comment.close").to_string())
        .on_click(cx.listener(move |comments, _, _, cx| {
            comments.change(|store| store.close(id), cx);
        }));
    let reopen = comment.answer.as_ref().map(|_| {
        Button::new(("reopen-comment", number))
            .ghost()
            .small()
            .label(t!("comment.reopen").to_string())
            .on_click(cx.listener(move |comments, _, _, cx| {
                comments.change(|store| store.reopen(id), cx);
            }))
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(comment.text.clone())
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(cx.theme().muted_foreground)
                        .child(status.to_string()),
                )
                .children(reopen)
                .child(close),
        )
        .into_any_element()
}

impl From<Comment> for SavedComment {
    fn from(comment: Comment) -> Self {
        let place = &comment.place;
        let side = match place.side {
            Side::Old => DiffSide::Original,
            Side::New => DiffSide::Modified,
        };
        Self {
            line: CommentedLine {
                position: DiffLinePosition::new(place.path.clone(), side, place.line),
                code: place.code.clone().into(),
                is_lost: false,
            },
            comment,
        }
    }
}

impl CommentedLine {
    fn place(&self) -> CommentPlace {
        CommentPlace {
            path: self.position.path().to_string(),
            side: match self.position.side() {
                DiffSide::Original => Side::Old,
                DiffSide::Modified => Side::New,
            },
            line: self.position.line(),
            code: self.code.to_string(),
        }
    }

    fn at(position: DiffLinePosition, files: &[DiffFile]) -> Self {
        let code = files
            .iter()
            .filter(|file| file.path() == position.path())
            .flat_map(DiffFile::source_lines)
            .find(|(line, _)| *line == position)
            .map(|(_, code)| code.clone())
            .unwrap_or_default();
        Self {
            position,
            code,
            is_lost: false,
        }
    }

    /// Finds the line after an edit, also when the edit changed that very line.
    fn follow_code(&mut self, before: &[DiffFile], now: &[DiffFile]) {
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

    /// Finds the line without knowing what happened, such as after a restart.
    fn find_again(&mut self, files: &[DiffFile]) {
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

    fn lines_in(&self, files: &[DiffFile]) -> Vec<(usize, SharedString)> {
        files
            .iter()
            .filter(|file| file.path() == self.position.path())
            .flat_map(DiffFile::source_lines)
            .filter(|(line, _)| line.side() == self.position.side())
            .map(|(line, code)| (line.line(), code.clone()))
            .collect()
    }

    fn annotation(&self, id: ElementId) -> DiffAnnotation {
        if self.is_lost {
            DiffAnnotation::file(id, self.position.path().clone())
        } else {
            DiffAnnotation::line(id, self.position.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(line.annotation("id".into()).position(), None);

        line.follow_code(&[], &files("one\n+new\n+two\n+three"));
        assert_eq!(line.annotation("id".into()).position(), Some(&position(4)));
    }

    #[test]
    fn after_a_restart_a_changed_line_is_found_by_its_number() {
        let mut line = CommentedLine::at(position(2), &files("one\n+two"));

        line.find_again(&files("one\n+changed"));

        assert_eq!(line.annotation("id".into()).position(), Some(&position(2)));
    }

    /// Where a comment on a line of the new code ends up. Null when it is at the top of the file.
    fn line_after(before: &str, line: usize, now: &str) -> Option<usize> {
        let before = files(before);
        let mut commented = CommentedLine::at(position(line), &before);
        commented.follow_code(&before, &files(now));
        commented
            .annotation("id".into())
            .position()
            .map(DiffLinePosition::line)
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
