mod line;

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffAnnotation, DiffFile, DiffLinePosition, DiffState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, SharedString, Styled as _, Subscription, Task,
    Window, div,
};
use offleash_core::comments::{
    Comment, CommentError, CommentPlace, CommentStore, NewComment, Side, WorktreeKey,
};
use offleash_core::git::read_git;
use offleash_core::version::Version;
use rust_i18n::t;

use crate::comments::line::CommentedLine;
pub use crate::comments::line::follow_line;
use crate::error_text::ErrorText as _;
use crate::time::text_for_age;

const DRAFT_ID: &str = "draft";
const SAVED_ID: &str = "comment";

/// The comments on the worktree of a review.
#[derive(Default)]
pub struct Comments {
    /// Null until the review is loaded.
    saved_in: Option<SavedIn>,
    saved: Vec<SavedComment>,
    /// Every comment ever written here.
    history: Vec<Comment>,
    /// Closed on this screen, so it can still be undone.
    closed: Vec<i64>,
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
    pub version: Version,
    /// Null when a commit is checked out.
    pub branch: Option<String>,
}

impl SavedIn {
    /// One without a branch is about what is in the worktree.
    fn has_code_of(&self, comment: &Comment) -> bool {
        match &comment.branch {
            None => self.version == Version::Worktree,
            branch => *branch == self.branch,
        }
    }

    fn add(&self, place: &CommentPlace, text: &str, is_held: bool) -> Result<(), CommentError> {
        // A new repository has no commit yet.
        let commit = read_git(&self.root, &["rev-parse", "--verify", self.version.tip()])
            .map(|commit| commit.trim_end().to_owned())
            .unwrap_or_default();
        let comment = NewComment {
            commit: &commit,
            branch: self.branch.as_deref(),
            place,
            text,
            is_held,
        };
        self.store.add(&self.worktree, &comment)
    }
}

struct SavedComment {
    comment: Comment,
    line: CommentedLine,
}

struct Draft {
    line: CommentedLine,
    /// The answered comment it is a reply to. Null for a new comment.
    reply_to: Option<i64>,
    input: Entity<InputState>,
    /// The next cancel throws the text away.
    has_warned: bool,
    _enter: Subscription,
}

/// What the user can do with a comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentChange {
    Close,
    UndoClose,
}

const OPENED_CODE: &str = "opened code";

/// Something else to show between the lines, above the comments of the same line.
pub struct OpenedUnder {
    pub line: DiffLinePosition,
    pub show: Box<dyn Fn(&mut App) -> AnyElement>,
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

    /// The line that is being commented on.
    pub fn draft_line(&self) -> Option<&DiffLinePosition> {
        self.draft.as_ref().map(|draft| &draft.line.position)
    }

    /// The text that is being written, for when its line is not on screen.
    pub fn show_loose_draft(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let line = self.draft_line()?;
        let place = format!("{}:{}", line.path(), line.line());
        let quiet = cx.theme().muted_foreground;
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .child(div().px_4().pt_2().text_color(quiet).child(place))
                .child(self.show(&DRAFT_ID.into(), cx))
                .into_any_element(),
        )
    }

    pub fn history(&self) -> Vec<Comment> {
        self.history.clone()
    }

    pub fn find(&self, id: i64) -> Option<&Comment> {
        self.history.iter().find(|comment| comment.id == id)
    }

    /// The code of another branch is not on screen.
    pub fn is_about_shown_code(&self, comment: &Comment) -> bool {
        let saved_in = self.saved_in.as_ref();
        saved_in.is_some_and(|saved_in| saved_in.has_code_of(comment))
    }

    /// Where the code of a comment is now.
    pub fn find_line(&self, id: i64) -> Option<DiffLinePosition> {
        let shown = self.saved.iter().find(|saved| saved.comment.id == id);
        if let Some(shown) = shown {
            return Some(shown.line.position.clone());
        }
        let closed = self.find(id)?;
        Some(CommentedLine::from(&closed.place).position)
    }

    /// Why comments could not be read or saved the last time.
    pub fn problem(&self) -> Option<&SharedString> {
        self.problem.as_ref()
    }

    fn read_again(&mut self, cx: &mut Context<Self>) {
        let Some(saved_in) = &self.saved_in else {
            return;
        };
        match saved_in.store.read_all(&saved_in.worktree) {
            Ok(history) => {
                self.problem = None;
                let comments: Vec<Comment> = history
                    .iter()
                    .filter(|comment| saved_in.has_code_of(comment))
                    .filter(|comment| !comment.is_closed)
                    .cloned()
                    .collect();
                self.history = history;
                let shown = std::mem::take(&mut self.saved);
                // Closed ones are not in the database's answer, but stay to undo it.
                let closed = shown
                    .iter()
                    .filter(|one| self.closed.contains(&one.comment.id))
                    .map(|one| one.comment.clone());
                self.saved = comments
                    .into_iter()
                    .chain(closed)
                    .map(SavedComment::from)
                    .collect();
                self.move_lines(|saved, files| {
                    // A comment that is already on screen stays where it is.
                    match shown.iter().find(|one| one.comment.id == saved.comment.id) {
                        Some(shown) => saved.line = shown.line.clone(),
                        None => saved.line.find_again(files),
                    }
                });
            }
            Err(error) => {
                let text = t!("comment.not_read", reason = error.text()).to_string();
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
        as_new_line: impl Fn(DiffLinePosition, &App) -> DiffLinePosition + 'static,
        opened: Option<OpenedUnder>,
        since_review: &HashSet<SharedString>,
        cx: &App,
    ) -> Diff {
        let state = state.clone();
        let started = comments.clone();
        let shown = comments.clone();
        let place = opened
            .iter()
            .map(|opened| DiffAnnotation::line(OPENED_CODE, opened.line.clone()));
        let places = place.chain(comments.read(cx).places(since_review));
        diff.annotations(places)
            .on_add_annotation(move |range, window, cx| {
                let position = |side, line| {
                    as_new_line(DiffLinePosition::new(range.path().clone(), side, line), cx)
                };
                let first = position(range.side(), range.start());
                let last = position(range.end_side(), range.end());
                let line = CommentedLine::at(last, state.read(cx).files()).starting_at(&first);
                started.update(cx, |comments, cx| comments.start(line, None, window, cx));
            })
            .render_annotation(move |annotation, _, cx| match &opened {
                Some(opened) if *annotation.id() == OPENED_CODE.into() => (opened.show)(cx),
                _ => shown.update(cx, |comments, cx| {
                    comments.show(annotation.id(), cx).into_any_element()
                }),
            })
    }

    fn places(&self, since_review: &HashSet<SharedString>) -> Vec<DiffAnnotation> {
        let saved = self.saved.iter().enumerate().map(|(number, comment)| {
            comment
                .line
                .annotation((SAVED_ID, number).into(), since_review)
        });
        let draft = self
            .draft
            .iter()
            .map(|draft| draft.line.annotation(DRAFT_ID.into(), since_review));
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
            // Old lines only move with another base, which says nothing about the comment.
            if line == line_before || saved.comment.place.side == Side::Old {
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

    pub fn start_at(
        &mut self,
        line: DiffLinePosition,
        files: &[DiffFile],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start(CommentedLine::at(line, files), None, window, cx);
    }

    fn reply(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let answered = self.saved.iter().find(|saved| saved.comment.id == id);
        if let Some(line) = answered.map(|saved| saved.line.clone()) {
            self.start(line, Some(id), window, cx);
        }
    }

    fn start(
        &mut self,
        line: CommentedLine,
        reply_to: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = &mut self.draft {
            // Text that was already typed moves along to the new line.
            draft.line = line;
            draft.reply_to = reply_to;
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
                comments.save(comments.has_held(), cx);
            }
        });
        self.draft = Some(Draft {
            line,
            reply_to,
            input,
            has_warned: false,
            _enter: enter,
        });
        cx.notify();
    }

    /// How many comments wait until the user sends them.
    pub fn count_held(&self) -> usize {
        let open = self.history.iter().filter(|comment| !comment.is_closed);
        open.filter(|comment| comment.is_held).count()
    }

    /// How many answers the user has not closed or replied to yet.
    pub fn count_answered(&self) -> usize {
        let open = self.history.iter().filter(|comment| !comment.is_closed);
        open.filter(|comment| comment.answer.is_some()).count()
    }

    fn has_held(&self) -> bool {
        self.count_held() > 0
    }

    pub fn send_held(&mut self, cx: &mut Context<Self>) {
        let Some(saved_in) = &self.saved_in else {
            return;
        };
        let result = saved_in.store.send_held(&saved_in.worktree);
        self.take_over(result, cx);
    }

    /// Shows what was saved, or why it wasn't.
    fn take_over(&mut self, result: Result<(), CommentError>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => self.read_again(cx),
            Err(error) => {
                let text = t!("comment.not_saved", reason = error.text()).to_string();
                self.problem = Some(text.into());
                cx.notify();
            }
        }
    }

    fn save(&mut self, is_held: bool, cx: &mut Context<Self>) {
        let (Some(draft), Some(saved_in)) = (&self.draft, &mut self.saved_in) else {
            return;
        };
        let text = draft.input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }

        let result = match draft.reply_to {
            Some(id) => saved_in.store.reply(id, &text, is_held),
            None => saved_in.add(&draft.line.place(), &text, is_held),
        };
        if result.is_ok() {
            self.draft = None;
        }
        self.take_over(result, cx);
    }

    pub fn change(&mut self, id: i64, change: CommentChange, cx: &mut Context<Self>) {
        match change {
            CommentChange::Close => self.closed.push(id),
            CommentChange::UndoClose => self.closed.retain(|closed| *closed != id),
        }
        let Some(saved_in) = &self.saved_in else {
            return;
        };
        let result = match change {
            CommentChange::Close => saved_in.store.close(id),
            CommentChange::UndoClose => saved_in.store.undo_close(id),
        };
        self.take_over(result, cx);
    }

    /// Typed text needs a second cancel, because it can't be brought back.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        let is_writing = self.is_writing(cx);
        match &mut self.draft {
            Some(draft) if is_writing && !draft.has_warned => draft.has_warned = true,
            _ => self.draft = None,
        }
        cx.notify();
    }

    fn show(&self, id: &ElementId, cx: &Context<Self>) -> AnyElement {
        let content = match (id, &self.draft) {
            (ElementId::NamedInteger(_, number), _) => {
                let comment = &self.saved[*number as usize].comment;
                if self.closed.contains(&comment.id) {
                    show_closed(comment, cx)
                } else {
                    show_saved(comment, cx)
                }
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
        // After the first one is held back, the user is collecting them.
        let has_held = self.has_held();
        let send = Button::new("save-comment")
            .small()
            .label(t!("comment.send").to_string())
            .tooltip(t!("comment.send_reason").to_string())
            .on_click(cx.listener(|comments, _, _, cx| comments.save(false, cx)));
        let hold = Button::new("hold-comment")
            .small()
            .label(t!("comment.hold").to_string())
            .tooltip(t!("comment.hold_reason").to_string())
            .on_click(cx.listener(|comments, _, _, cx| comments.save(true, cx)));
        let (first, second) = if has_held { (hold, send) } else { (send, hold) };
        let cancel_text = if draft.has_warned {
            t!("comment.discard")
        } else {
            t!("comment.cancel")
        };
        let cancel = Button::new("cancel-comment")
            .ghost()
            .small()
            .label(cancel_text.to_string())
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
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(first.primary())
                    .child(second.ghost())
                    .child(cancel),
            )
            .into_any_element()
    }
}

/// What happened to a comment, and how long ago.
pub fn text_for_status(comment: &Comment) -> SharedString {
    let now = SystemTime::now();
    let age = |moment| text_for_age(Some(moment), now);
    let text = match (comment.handled_at, comment.sent_at) {
        (None, _) if comment.is_held => t!("comment.held"),
        (Some(handled_at), _) => t!("comment.handled", age = age(handled_at)),
        (None, Some(sent_at)) => t!("comment.seen", age = age(sent_at)),
        (None, None) => t!("comment.not_seen"),
    };
    text.to_string().into()
}

/// What the user and an agent said to each other, in that order.
pub fn show_conversation(comment: &Comment, cx: &App) -> Vec<AnyElement> {
    let earlier = comment.earlier.iter();
    let earlier = earlier.map(|exchange| (&exchange.text, Some(&exchange.answer)));
    let last = (&comment.text, comment.answer.as_ref());
    let mut parts = Vec::new();
    for (text, answer) in earlier.chain([last]) {
        parts.push(div().child(text.clone()).into_any_element());
        parts.extend(answer.map(|answer| show_answer(answer.clone(), cx).into_any_element()));
    }
    parts
}

/// What an agent did about a comment, set apart from what the user wrote.
fn show_answer(answer: String, cx: &App) -> impl IntoElement {
    div()
        .pl_2()
        .border_l_2()
        .border_color(cx.theme().success)
        .child(answer)
}

fn show_closed(comment: &Comment, cx: &Context<Comments>) -> AnyElement {
    let id = comment.id;
    let undo =
        Button::new(("undo-close", id as usize))
            .ghost()
            .small()
            .label(t!("comment.undo").to_string())
            .on_click(cx.listener(move |comments, _, _, cx| {
                comments.change(id, CommentChange::UndoClose, cx)
            }));
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().child(t!("comment.closed").to_string()))
        .child(undo)
        .into_any_element()
}

fn show_saved(comment: &Comment, cx: &Context<Comments>) -> AnyElement {
    let id = comment.id;
    let number = id as usize;
    let close = Button::new(("close-comment", number))
        .ghost()
        .small()
        .label(t!("comment.close").to_string())
        .on_click(cx.listener(move |comments, _, _, cx| {
            comments.change(id, CommentChange::Close, cx);
        }));
    let reply = comment.answer.as_ref().map(|_| {
        Button::new(("reply-to-comment", number))
            .ghost()
            .small()
            .label(t!("comment.reply").to_string())
            .on_click(cx.listener(move |comments, _, window, cx| {
                comments.reply(id, window, cx);
            }))
    });
    let place = &comment.place;
    let lines = (place.lines_above > 0).then(|| {
        let first = place.line.saturating_sub(place.lines_above).max(1);
        let text = t!("comment.lines", first = first, last = place.line);
        div()
            .text_color(cx.theme().muted_foreground)
            .child(text.to_string())
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .children(lines)
        .children(show_conversation(comment, cx))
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
                        .child(text_for_status(comment)),
                )
                .children(reply)
                .child(close),
        )
        .into_any_element()
}

impl From<Comment> for SavedComment {
    fn from(comment: Comment) -> Self {
        Self {
            line: CommentedLine::from(&comment.place),
            comment,
        }
    }
}
