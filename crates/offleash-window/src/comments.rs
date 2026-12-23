mod line;
mod saved_in;

use std::time::{Duration, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffAnnotation, DiffFile, DiffLinePosition, DiffState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, SharedString,
    Styled as _, Subscription, Task, Window, div,
};
use offleash_core::comments::{Comment, CommentError, Side};
use rust_i18n::t;

use crate::background::BackgroundStore;
use crate::comments::line::CommentedLine;
pub use crate::comments::line::follow_line;
use crate::comments::saved_in::ReadComments;
pub use crate::comments::saved_in::{SavedIn, ShownCode};
use crate::error_text::ErrorText as _;
use crate::time::text_for_age;

const DRAFT_ID: &str = "draft";
const SAVED_ID: &str = "comment";

/// The comments on the worktree of a review.
pub struct Comments {
    store: BackgroundStore<SavedIn>,
    code: ShownCode,
    saved: Vec<SavedComment>,
    /// Every comment ever written here.
    history: Vec<Comment>,
    /// The page of someone else's pull request. Null for the user's own work.
    pull_request: Option<SharedString>,
    /// The next try makes it the user's own work.
    has_tried_to_end_pull_request: bool,
    /// Closed on this screen, so it can still be undone.
    closed: Vec<i64>,
    draft: Option<Draft>,
    /// The changes as they are now, to find the lines in.
    files: Vec<DiffFile>,
    problem: Option<SharedString>,
    _refreshing: Task<()>,
}

struct SavedComment {
    comment: Comment,
    line: CommentedLine,
    /// Null when the line in the database is the newest.
    line_being_saved: Option<usize>,
}

struct Draft {
    line: CommentedLine,
    /// The answered comment it is a reply to. Null for a new comment.
    reply_to: Option<i64>,
    input: Entity<InputState>,
    is_saving: bool,
    /// The next cancel throws the text away. Starts again with every change of the text, like the one below.
    has_tried_to_cancel: bool,
    /// The next try to close the window throws the text away.
    has_tried_to_leave: bool,
    _events: Subscription,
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
    pub fn new(
        saved_in: SavedIn,
        files: Vec<DiffFile>,
        refresh_time: Duration,
        cx: &mut Context<Self>,
    ) -> Self {
        let refreshing = cx.spawn(async move |comments, cx| {
            loop {
                let reading =
                    comments.update(cx, |comments, _| comments.store.run(SavedIn::read_changed));
                let Ok(reading) = reading else {
                    return;
                };
                let read = reading.await;
                let shown = comments.update(cx, |comments, cx| match read {
                    Ok(None) => {}
                    Ok(Some(history)) => comments.show_history(Ok(history), cx),
                    Err(error) => comments.show_history(Err(error), cx),
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(refresh_time).await;
            }
        });
        Self {
            code: saved_in.code.clone(),
            store: BackgroundStore::new(saved_in, cx),
            saved: Vec::new(),
            history: Vec::new(),
            pull_request: None,
            has_tried_to_end_pull_request: false,
            closed: Vec::new(),
            draft: None,
            files,
            problem: None,
            _refreshing: refreshing,
        }
    }

    /// Whether there is text that isn't saved yet.
    pub fn is_writing(&self, cx: &App) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|draft| !draft.input.read(cx).value().trim().is_empty())
    }

    /// Whether the keys go to the text field.
    pub fn is_typing(&self, window: &Window, cx: &App) -> bool {
        let draft = self.draft.as_ref();
        draft.is_some_and(|draft| draft.input.focus_handle(cx).is_focused(window))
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
        self.code.has(comment)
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

    fn show_history(&mut self, read: Result<ReadComments, CommentError>, cx: &mut Context<Self>) {
        cx.notify();
        let read = match read {
            Ok(read) => read,
            Err(error) => {
                let text = t!("comment.not_read", reason = error.text()).to_string();
                self.problem = Some(text.into());
                return;
            }
        };
        self.history = read.history;
        self.pull_request = read.pull_request.map(SharedString::from);
        self.has_tried_to_end_pull_request = false;
        self.problem = None;
        let shown = std::mem::take(&mut self.saved);
        let open = self
            .history
            .iter()
            .filter(|comment| self.code.has(comment) && !comment.is_closed);
        // Closed ones stay to undo it.
        let closed = shown
            .iter()
            .map(|one| &one.comment)
            .filter(|comment| self.closed.contains(&comment.id));
        let comments: Vec<Comment> = open.chain(closed).cloned().collect();
        let find_shown = |id| shown.iter().find(|one| one.comment.id == id);
        let saved = comments.into_iter().map(|comment| {
            let shown = find_shown(comment.id);
            let mut saved = SavedComment::from(comment);
            match shown {
                None => saved.line.find_again(&self.files),
                // Another tab with the same code moved it already.
                Some(shown)
                    if shown.line_being_saved.is_none()
                        && shown.comment.place.line != saved.comment.place.line => {}
                // A comment that is already on screen stays where it is.
                Some(shown) => {
                    saved.line = shown.line.clone();
                    saved.line_being_saved = shown.line_being_saved;
                }
            }
            saved
        });
        self.saved = saved.collect();
        self.save_lines(cx);
    }

    /// Shows the comments between the lines, with a button on each line to add one.
    pub fn show_in(
        comments: &Entity<Self>,
        diff: Diff,
        state: &Entity<DiffState>,
        as_new_line: impl Fn(DiffLinePosition, &App) -> DiffLinePosition + 'static,
        opened: Option<OpenedUnder>,
        place_on_page: impl Fn(&DiffLinePosition) -> Option<DiffLinePosition>,
        cx: &App,
    ) -> Diff {
        let state = state.clone();
        let started = comments.clone();
        let shown = comments.clone();
        let place = opened
            .iter()
            .map(|opened| DiffAnnotation::line(OPENED_CODE, opened.line.clone()));
        let places = place.chain(comments.read(cx).places(place_on_page));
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

    fn places(
        &self,
        place_on_page: impl Fn(&DiffLinePosition) -> Option<DiffLinePosition>,
    ) -> Vec<DiffAnnotation> {
        let saved = self.saved.iter().enumerate().map(|(number, comment)| {
            comment
                .line
                .annotation((SAVED_ID, number).into(), &place_on_page)
        });
        let draft = self
            .draft
            .iter()
            .map(|draft| draft.line.annotation(DRAFT_ID.into(), &place_on_page));
        saved.chain(draft).collect()
    }

    /// Keeps comments with their code after edits above it.
    pub fn follow_code(&mut self, files: Vec<DiffFile>, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.files, files);
        if let Some(draft) = &mut self.draft {
            draft.line.follow_code(&before, &self.files);
        }
        for saved in &mut self.saved {
            saved.line.follow_code(&before, &self.files);
        }
        self.save_lines(cx);
    }

    /// An agent has to hear the lines as they are now. If this fails, it still has the code.
    fn save_lines(&mut self, cx: &mut Context<Self>) {
        let mut moves = Vec::new();
        for saved in &mut self.saved {
            let line = saved.line.position.line();
            let last_line = saved.line_being_saved.unwrap_or(saved.comment.place.line);
            // Old lines only move with another base, which says nothing about the comment.
            if line != last_line && saved.comment.place.side != Side::Old {
                saved.line_being_saved = Some(line);
                moves.push((saved.comment.id, line));
            }
        }
        if moves.is_empty() {
            return;
        }
        let saving = self.store.run(move |saved_in| {
            let is_saved = saved_in.move_to_lines(&moves).is_ok();
            (moves, is_saved)
        });
        cx.spawn(async move |comments, cx| {
            let (moves, is_saved) = saving.await;
            let _ = comments.update(cx, |comments, _| {
                for (id, line) in moves {
                    comments.finish_move(id, line, is_saved);
                }
            });
        })
        .detach();
    }

    fn finish_move(&mut self, id: i64, line: usize, is_saved: bool) {
        let Some(saved) = self.saved.iter_mut().find(|saved| saved.comment.id == id) else {
            return;
        };
        if is_saved {
            saved.comment.place.line = line;
        }
        // It can have moved again in the meantime.
        if saved.line_being_saved == Some(line) {
            saved.line_being_saved = None;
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
            if draft.is_saving {
                return;
            }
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
        let events = cx.subscribe(&input, |comments, _, event, cx| match event {
            InputEvent::PressEnter { secondary, .. } => comments.save(*secondary, cx),
            InputEvent::Change => comments.forget_warnings(cx),
            InputEvent::Focus | InputEvent::Blur => {}
        });
        self.draft = Some(Draft {
            line,
            reply_to,
            input,
            is_saving: false,
            has_tried_to_cancel: false,
            has_tried_to_leave: false,
            _events: events,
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

    pub fn pull_request(&self) -> Option<&SharedString> {
        self.pull_request.as_ref()
    }

    pub fn has_tried_to_end_pull_request(&self) -> bool {
        self.has_tried_to_end_pull_request
    }

    /// From then on an agent changes the code for a comment, so the first try only warns.
    pub fn end_pull_request_review(&mut self, cx: &mut Context<Self>) {
        if !self.has_tried_to_end_pull_request {
            self.has_tried_to_end_pull_request = true;
            cx.notify();
            return;
        }
        self.change_saved(
            |saved_in| saved_in.store.end_pull_request_review(&saved_in.worktree),
            |_, _| {},
            cx,
        );
    }

    pub fn send_held(&self, cx: &mut Context<Self>) {
        self.change_saved(
            |saved_in| saved_in.store.send_held(&saved_in.worktree),
            |_, _| {},
            cx,
        );
    }

    /// Shows what was saved, or why it wasn't. `finish` hears first whether it was.
    fn change_saved(
        &self,
        change: impl FnOnce(&mut SavedIn) -> Result<(), CommentError> + Send + 'static,
        finish: impl FnOnce(&mut Self, bool) + 'static,
        cx: &mut Context<Self>,
    ) {
        let changing = self
            .store
            .run(move |saved_in| change(saved_in).map(|()| saved_in.read()));
        cx.spawn(async move |comments, cx| {
            let changed = changing.await;
            let _ = comments.update(cx, |comments, cx| {
                finish(comments, changed.is_ok());
                match changed {
                    Ok(history) => comments.show_history(history, cx),
                    Err(error) => {
                        let text = t!("comment.not_saved", reason = error.text()).to_string();
                        comments.problem = Some(text.into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// The text stays until it is really saved.
    fn save(&mut self, is_held: bool, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let text = draft.input.read(cx).value().trim().to_owned();
        if text.is_empty() || draft.is_saving {
            return;
        }

        draft.is_saving = true;
        let (reply_to, place) = (draft.reply_to, draft.line.place());
        self.change_saved(
            move |saved_in| match reply_to {
                Some(id) => saved_in.store.reply(id, &text, is_held),
                None => saved_in.add(&place, &text, is_held),
            },
            |comments, is_saved| match &mut comments.draft {
                Some(draft) if !is_saved => draft.is_saving = false,
                _ => comments.draft = None,
            },
            cx,
        );
        cx.notify();
    }

    pub fn change(&self, id: i64, change: CommentChange, cx: &mut Context<Self>) {
        self.change_saved(
            move |saved_in| match change {
                CommentChange::Close => saved_in.store.close(id),
                CommentChange::UndoClose => saved_in.store.undo_close(id),
            },
            move |comments, is_saved| match change {
                _ if !is_saved => {}
                CommentChange::Close => comments.closed.push(id),
                CommentChange::UndoClose => comments.closed.retain(|closed| *closed != id),
            },
            cx,
        );
    }

    /// Typed text needs a second cancel, because it can't be brought back.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        let is_writing = self.is_writing(cx);
        match &mut self.draft {
            Some(draft) if draft.is_saving => {}
            Some(draft) if is_writing && !draft.has_tried_to_cancel => {
                draft.has_tried_to_cancel = true;
            }
            _ => self.draft = None,
        }
        cx.notify();
    }

    /// The user was warned about the text as it was.
    fn forget_warnings(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.draft
            && (draft.has_tried_to_cancel || draft.has_tried_to_leave)
        {
            draft.has_tried_to_cancel = false;
            draft.has_tried_to_leave = false;
            cx.notify();
        }
    }

    pub fn ask_to_save(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.draft {
            draft.has_tried_to_leave = true;
            cx.notify();
        }
    }

    pub fn has_tried_to_leave(&self) -> bool {
        let draft = self.draft.as_ref();
        draft.is_some_and(|draft| draft.has_tried_to_leave)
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
        let cancel_text = if draft.has_tried_to_cancel {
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
            .child(Input::new(&draft.input).disabled(draft.is_saving))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .children(self.show_ways_to_save(cx))
                    .child(cancel),
            )
            .into_any_element()
    }

    /// Always in the same place. The first one is also what Enter does, and the second one Ctrl+Enter.
    fn show_ways_to_save(&self, cx: &Context<Self>) -> Vec<Button> {
        if self.pull_request.is_some() {
            let save = Button::new("save-comment")
                .primary()
                .small()
                .label(t!("comment.save").to_string())
                .tooltip(t!("comment.save_reason").to_string())
                .on_click(cx.listener(|comments, _, _, cx| comments.save(true, cx)));
            return vec![save];
        }
        let send = Button::new("save-comment")
            .primary()
            .small()
            .label(t!("comment.send").to_string())
            .tooltip(t!("comment.send_reason").to_string())
            .on_click(cx.listener(|comments, _, _, cx| comments.save(false, cx)));
        let hold = Button::new("hold-comment")
            .ghost()
            .small()
            .label(t!("comment.hold").to_string())
            .tooltip(t!("comment.hold_reason").to_string())
            .on_click(cx.listener(|comments, _, _, cx| comments.save(true, cx)));
        vec![send, hold]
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

/// Where an agent posted a comment. Null when its answer has no link.
fn find_link(answer: &str) -> Option<&str> {
    let link = answer
        .split_whitespace()
        .find(|word| word.starts_with("https://"))?;
    Some(link.trim_end_matches(['.', ',', ')']))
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
    let link = comment.answer.as_deref().and_then(find_link);
    let open = link.map(|link| {
        let link = link.to_owned();
        Button::new(("open-link", number))
            .ghost()
            .small()
            .label(t!("comment.open_link").to_string())
            .on_click(move |_, _, cx| cx.open_url(&link))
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
                .children(open)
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
            line_being_saved: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use gpui_kit::component::diff::DiffSide;
    use gpui_kit::{Empty, TestAppContext, VisualTestContext, init};
    use offleash_core::comments::{CommentPlace, CommentStore, NewComment, WorktreeKey};
    use offleash_core::version::Version;
    use tempfile::TempDir;

    use super::*;

    #[gpui_kit::test]
    fn text_typed_after_a_warning_gets_a_new_one(cx: &mut TestAppContext) {
        let data = TempDir::new().unwrap();
        let (comments, cx) = comments_in_a_window(&data, cx);
        start_draft(&comments, cx);
        type_text(&comments, "Use the clock", cx);

        comments.update(cx, |comments, cx| {
            comments.cancel(cx);
            comments.ask_to_save(cx);
            assert!(comments.has_tried_to_leave());
        });
        type_text(&comments, " here", cx);

        comments.update(cx, |comments, cx| {
            assert!(!comments.has_tried_to_leave());
            comments.cancel(cx);
            assert!(comments.is_writing(cx));
            comments.cancel(cx);
            assert!(!comments.is_writing(cx));
        });
    }

    #[test]
    fn finds_the_link_in_an_answer() {
        for (answer, link) in [
            (
                "Posted: https://a.b/pull/7#r1",
                Some("https://a.b/pull/7#r1"),
            ),
            ("See https://a.b/7, on line 3", Some("https://a.b/7")),
            ("It is checked on line 40", None),
        ] {
            assert_eq!(find_link(answer), link, "{answer}");
        }
    }

    #[gpui_kit::test]
    fn an_empty_draft_closes_without_a_warning(cx: &mut TestAppContext) {
        let data = TempDir::new().unwrap();
        let (comments, cx) = comments_in_a_window(&data, cx);
        start_draft(&comments, cx);

        comments.update(cx, |comments, cx| {
            comments.cancel(cx);
            assert_eq!(comments.draft_line(), None);
        });
    }

    #[gpui_kit::test]
    fn a_review_without_the_code_does_not_move_a_comment_back(cx: &mut TestAppContext) {
        let data = TempDir::new().unwrap();
        let place = CommentPlace {
            path: "a.txt".to_owned(),
            side: Side::New,
            line: 1,
            lines_above: 0,
            code: "save".to_owned(),
        };
        let comment = NewComment {
            commit: "",
            branch: None,
            place: &place,
            text: "Why?",
            is_held: false,
        };
        let store = saved_in(&data);
        store.store.add(&store.worktree, &comment).unwrap();
        let line = || store.store.read(&store.worktree).unwrap()[0].place.line;
        let open = |files, cx: &mut TestAppContext| {
            let comments = cx.new(|cx| Comments::new(saved_in(&data), files, REFRESH_TIME, cx));
            cx.run_until_parked();
            comments
        };
        let with_code = open(new_file("+save\n", 1), cx);
        let without_code = open(Vec::new(), cx);

        with_code.update(cx, |comments, cx| {
            comments.follow_code(new_file("+first\n+save\n", 2), cx);
        });
        cx.run_until_parked();
        assert_eq!(line(), 2);

        cx.executor().advance_clock(REFRESH_TIME * 2);
        cx.run_until_parked();
        assert_eq!(line(), 2);
        let shown = |comments: &Entity<Comments>, cx: &mut TestAppContext| {
            comments.read_with(cx, |comments, _| comments.saved[0].comment.place.line)
        };
        assert_eq!((shown(&with_code, cx), shown(&without_code, cx)), (2, 2));
    }

    const REFRESH_TIME: Duration = Duration::from_secs(1);

    fn saved_in(data: &TempDir) -> SavedIn {
        SavedIn {
            store: CommentStore::open(data.path()).unwrap(),
            worktree: WorktreeKey::find(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap(),
            root: PathBuf::new(),
            code: ShownCode {
                version: Version::Worktree,
                branch: None,
            },
            known_version: None,
        }
    }

    fn new_file(lines: &str, count: usize) -> Vec<DiffFile> {
        let patch = format!("--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1,{count} @@\n{lines}");
        DiffFile::parse(&patch).unwrap()
    }

    fn comments_in_a_window<'a>(
        data: &TempDir,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Comments>, &'a mut VisualTestContext) {
        cx.update(init);
        let (_, cx) = cx.add_window_view(|_, _| Empty);
        let saved_in = saved_in(data);
        let comments = cx.new(|cx| Comments::new(saved_in, Vec::new(), REFRESH_TIME, cx));
        (comments, cx)
    }

    fn start_draft(comments: &Entity<Comments>, cx: &mut VisualTestContext) {
        let line = DiffLinePosition::new("a.txt", DiffSide::Modified, 1);
        cx.update(|window, cx| {
            comments.update(cx, |comments, cx| comments.start_at(line, &[], window, cx));
        });
    }

    fn type_text(comments: &Entity<Comments>, text: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            let input = comments.read(cx).draft.as_ref().unwrap().input.clone();
            input.update(cx, |input, cx| input.insert(text.to_owned(), window, cx));
        });
    }
}
