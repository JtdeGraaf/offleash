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

struct CommentedLine {
    position: DiffLinePosition,
    code: SharedString,
    /// The line was edited away, so the comment moves to the top of the file.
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
                self.saved = comments.into_iter().map(SavedComment::from).collect();
                self.find_lines();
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
        self.files = files;
        if let Some(draft) = &mut self.draft {
            draft.line.follow_code(&self.files);
        }
        self.find_lines();
    }

    fn find_lines(&mut self) {
        for saved in &mut self.saved {
            let line_before = saved.line.position.line();
            saved.line.follow_code(&self.files);
            let line = saved.line.position.line();
            if line == line_before {
                continue;
            }
            // An agent has to hear the line as it is now. If this fails, it still has the code.
            if let Some(saved_in) = &self.saved_in {
                let _ = saved_in.store.move_to_line(saved.comment.id, line);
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

    fn follow_code(&mut self, files: &[DiffFile]) {
        let nearest = files
            .iter()
            .filter(|file| file.path() == self.position.path())
            .flat_map(DiffFile::source_lines)
            .filter(|(line, code)| line.side() == self.position.side() && **code == self.code)
            .map(|(line, _)| line)
            .min_by_key(|line| line.line().abs_diff(self.position.line()));
        self.is_lost = nearest.is_none();
        if let Some(position) = nearest {
            self.position = position;
        }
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
        let mut line = commented("@@ -1,2 +1,3 @@\n one\n+same\n+same\n", 3);

        line.follow_code(&files("@@ -1,2 +1,5 @@\n one\n+new\n+same\n+same\n+same\n"));
        assert_eq!((line.position.line(), line.is_lost), (3, false));

        line.follow_code(&files("@@ -1,2 +1,4 @@\n+a\n+b\n+c\n+same\n one\n"));
        assert_eq!((line.position.line(), line.is_lost), (4, false));
    }

    #[test]
    fn a_comment_goes_to_the_file_while_its_line_is_gone() {
        let mut line = commented("@@ -1 +1,2 @@\n one\n+two\n", 2);

        line.follow_code(&files("@@ -1 +1,2 @@\n one\n+three\n"));
        assert_eq!(line.annotation("id".into()).position(), None);

        line.follow_code(&files("@@ -1 +1,2 @@\n one\n+two\n"));
        assert_eq!(line.annotation("id".into()).position(), Some(&position(2)));
    }

    fn commented(hunk: &str, line: usize) -> CommentedLine {
        CommentedLine::at(position(line), &files(hunk))
    }

    fn position(line: usize) -> DiffLinePosition {
        DiffLinePosition::new("a.txt", DiffSide::Modified, line)
    }

    fn files(hunk: &str) -> Vec<DiffFile> {
        // The counts in the test hunks don't matter here, so they are worked out.
        let body = hunk.split_once('\n').unwrap().1;
        let old = body.lines().filter(|line| !line.starts_with('+')).count();
        let new = body.lines().filter(|line| !line.starts_with('-')).count();
        DiffFile::parse(&format!(
            "--- a/a.txt\n+++ b/a.txt\n@@ -1,{old} +1,{new} @@\n{body}"
        ))
        .unwrap()
    }
}
