mod discussions;
mod line;
mod places;
mod saved_in;

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffAnnotation, DiffFile, DiffLinePosition, DiffState};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, ClipboardItem, Context, Div, ElementId, Entity,
    EventEmitter, Focusable as _, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, RenderOnce, SharedString, Styled as _, Subscription, Task, Window, div,
    rems,
};
use offleash_core::comments::{
    About, AnswerOrder, Comment, CommentCounts, CommentError, CommentPlace, PagePlace, Side,
    find_next_answer,
};
use offleash_core::sessions::SessionStatus;
use rust_i18n::t;

use crate::background::BackgroundStore;
pub use crate::comments::discussions::{ShownDiscussion, show_message};
use crate::comments::line::CommentedLine;
pub use crate::comments::line::{ShownAbout, follow_line};
use crate::comments::places::{AnswerPlace, find_places, show_places};
use crate::comments::saved_in::ReadComments;
pub use crate::comments::saved_in::{SavedIn, ShownCode};
use crate::error_text::ErrorText as _;
use crate::menus::{menu_item, show_more};
use crate::time::text_for_age;

const DRAFT_ID: &str = "draft";
const SAVED_ID: &str = "comment";

/// The text field grows with its text up to here, and scrolls after that.
const MOST_LINES_IN_FIELD: usize = 8;
/// Longer lines are hard to read.
const WIDEST_CARD_REMS: f32 = 52.;

/// The comments on the worktree of a review.
pub struct Comments {
    store: BackgroundStore<SavedIn>,
    code: ShownCode,
    saved: Vec<SavedComment>,
    /// Every comment ever written here.
    history: Vec<Comment>,
    /// The number of the read it comes from.
    last_read: usize,
    /// What others said on the pull request before.
    discussions: Vec<ShownDiscussion>,
    /// The page of someone else's pull request. Null for the user's own work.
    pull_request: Option<SharedString>,
    /// Of the worktree, for who has to find it.
    folder: String,
    /// What the session that gets the comments does. Null when that is not known.
    session: Option<SessionStatus>,
    /// The question is on screen whether it is the user's own work after all.
    asks_to_end_pull_request: bool,
    /// Closed on this screen, so it can still be undone.
    closed: Vec<i64>,
    draft: Option<Draft>,
    /// The changes as they are now, to find the lines in.
    files: Vec<DiffFile>,
    problem: Option<SharedString>,
    /// Null when nobody can remember them.
    remember: Option<Remember>,
    /// By the number of the comment.
    remembering: BTreeMap<i64, Remembering>,
    /// Those that are not saved yet.
    sending: Vec<Request>,
    _refreshing: Task<()>,
}

/// Gets the number of a comment that the user wants to say only once.
type Remember = Rc<dyn Fn(i64, &mut Window, &mut App)>;

/// How far a comment is on its way to a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remembering {
    /// The user has something open for it already.
    Busy,
    Done,
}

enum WayToRemember {
    Offered(Remember),
    Done,
}

/// What the user asked an agent with a button.
struct Request {
    text: String,
    asks_about: Option<i64>,
}

struct SavedComment {
    comment: Comment,
    about: ShownAbout,
    places: Vec<AnswerPlace>,
    /// Null when the line in the database is the newest.
    line_being_saved: Option<usize>,
}

struct Draft {
    about: ShownAbout,
    purpose: Purpose,
    input: Entity<TextareaState>,
    is_saving: bool,
    /// The next cancel throws the text away. Starts again with every change of the text, like the one below.
    has_tried_to_cancel: bool,
    /// The next try to close the window throws the text away.
    has_tried_to_leave: bool,
    _events: Subscription,
}

/// What the text will be. Each number is that of a comment.
#[derive(Clone)]
enum Purpose {
    New,
    ReplyTo(i64),
    Edit { id: i64, text_before: String },
}

/// What the user can do with a comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentChange {
    Close,
    UndoClose,
}

/// Something else to show between the code, above the comments in the same place.
pub struct BetweenCode {
    pub place: DiffAnnotation,
    pub show: Box<dyn Fn(&mut App) -> AnyElement>,
}

/// An agent starts with them from here on. Not for the next ones while it still has some to do.
pub struct CommentsSent;

impl EventEmitter<CommentsSent> for Comments {}

/// The user wants to see a line that an agent changed.
pub struct PlaceChosen(pub DiffLinePosition);

impl EventEmitter<PlaceChosen> for Comments {}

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
            folder: saved_in.root.display().to_string(),
            code: saved_in.code.clone(),
            store: BackgroundStore::new(saved_in, cx),
            saved: Vec::new(),
            history: Vec::new(),
            last_read: 0,
            discussions: Vec::new(),
            pull_request: None,
            session: None,
            asks_to_end_pull_request: false,
            closed: Vec::new(),
            draft: None,
            files,
            problem: None,
            remember: None,
            remembering: BTreeMap::new(),
            sending: Vec::new(),
            _refreshing: refreshing,
        }
    }

    /// Puts a button for it on every comment about code.
    pub fn offer_to_remember(&mut self, remember: impl Fn(i64, &mut Window, &mut App) + 'static) {
        self.remember = Some(Rc::new(remember));
    }

    pub fn show_remembering(
        &mut self,
        remembering: BTreeMap<i64, Remembering>,
        cx: &mut Context<Self>,
    ) {
        if self.remembering != remembering {
            self.remembering = remembering;
            cx.notify();
        }
    }

    /// Whether there is text that isn't saved yet.
    pub fn is_writing(&self, cx: &App) -> bool {
        self.draft.as_ref().is_some_and(|draft| {
            let text = draft.input.read(cx).value();
            let text = text.trim();
            let is_as_before =
                matches!(&draft.purpose, Purpose::Edit { text_before, .. } if text_before == text);
            !text.is_empty() && !is_as_before
        })
    }

    /// Whether the keys go to the text field.
    pub fn is_typing(&self, window: &Window, cx: &App) -> bool {
        let draft = self.draft.as_ref();
        draft.is_some_and(|draft| draft.input.focus_handle(cx).is_focused(window))
    }

    pub fn focus_draft(&self, window: &mut Window, cx: &mut App) {
        if let Some(draft) = &self.draft {
            draft.input.focus_handle(cx).focus(window, cx);
        }
    }

    /// What is being commented on.
    pub fn draft_about(&self) -> Option<&ShownAbout> {
        self.draft.as_ref().map(|draft| &draft.about)
    }

    /// The text that is being written, for when what it is about is not on screen.
    pub fn show_loose_draft(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let place = match self.draft_about()? {
            ShownAbout::Everything => t!("comment.on_everything").to_string(),
            ShownAbout::File(path) => path.to_string(),
            ShownAbout::Page(place) => format!("{} {}", text_for_page(place), place.element),
            ShownAbout::Line(line) => {
                format!("{}:{}", line.position.path(), line.position.line())
            }
        };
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

    pub fn discussions(&self) -> &[ShownDiscussion] {
        &self.discussions
    }

    pub fn session(&self) -> Option<SessionStatus> {
        self.session
    }

    pub fn show_session(&mut self, session: Option<SessionStatus>, cx: &mut Context<Self>) {
        if self.session != session {
            self.session = session;
            cx.notify();
        }
    }

    pub fn find(&self, id: i64) -> Option<&Comment> {
        self.history.iter().find(|comment| comment.id == id)
    }

    pub fn find_next_answer(&self, after: Option<AnswerOrder>) -> Option<i64> {
        find_next_answer(&self.history, after)
    }

    /// The answers in which an agent asks for a decision. The ones on all changes are on the start page already.
    pub fn questions(&self) -> impl Iterator<Item = &Comment> {
        let here = self.history.iter().filter(|one| self.code.has(one));
        here.filter(|one| one.needs_user && !one.is_closed && one.about.path().is_some())
    }

    /// The code of another branch is not on screen.
    pub fn is_about_shown_code(&self, comment: &Comment) -> bool {
        self.code.has(comment)
    }

    /// What a comment is about, with its code where it is now.
    pub fn find_about(&self, id: i64) -> Option<ShownAbout> {
        let shown = self.saved.iter().find(|saved| saved.comment.id == id);
        if let Some(shown) = shown {
            return Some(shown.about.clone());
        }
        let closed = self.find(id)?;
        Some(ShownAbout::from(&closed.about))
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
        if read.number < self.last_read {
            return;
        }
        self.last_read = read.number;
        self.history = read.history;
        self.pull_request = read.pull_request.map(SharedString::from);
        let discussions = read.discussions.into_iter();
        self.discussions = discussions
            .map(|one| ShownDiscussion::update(&self.discussions, one, &self.files))
            .collect();
        self.asks_to_end_pull_request = false;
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
            let places = shown.map_or(&[][..], |shown| &shown.places);
            saved.places = find_places(&saved.comment, places, &self.files);
            match shown {
                None => saved.about.find_again(&self.files),
                // Another tab with the same code moved it already.
                Some(shown)
                    if shown.line_being_saved.is_none()
                        && shown.comment.about != saved.comment.about => {}
                // A comment that is already on screen stays where it is.
                Some(shown) => {
                    saved.about = shown.about.clone();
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
        others: Vec<BetweenCode>,
        place_on_page: impl Fn(&DiffLinePosition) -> Option<DiffLinePosition>,
        cx: &App,
    ) -> Diff {
        let state = state.clone();
        let started = comments.clone();
        let shown = comments.clone();
        let places = others.iter().map(|other| other.place.clone());
        let places = places.chain(comments.read(cx).places(place_on_page));
        diff.annotations(places)
            .on_add_annotation(move |range, window, cx| {
                let position = |side, line| {
                    as_new_line(DiffLinePosition::new(range.path().clone(), side, line), cx)
                };
                let first = position(range.side(), range.start());
                let last = position(range.end_side(), range.end());
                let files = state.read(cx).files().to_vec();
                started.update(cx, |comments, cx| {
                    comments.start_on_lines(&first, last, &files, window, cx);
                });
            })
            .render_annotation(move |annotation, _, cx| {
                let id = annotation.id();
                match others.iter().find(|other| other.place.id() == id) {
                    Some(other) => (other.show)(cx),
                    None => {
                        shown.update(cx, |comments, cx| comments.show(id, cx).into_any_element())
                    }
                }
            })
    }

    fn places(
        &self,
        place_on_page: impl Fn(&DiffLinePosition) -> Option<DiffLinePosition>,
    ) -> Vec<DiffAnnotation> {
        let saved = self
            .saved_to_show()
            .filter_map(|(id, saved)| saved.about.annotation(id, &place_on_page));
        let draft = self
            .draft
            .iter()
            .filter_map(|draft| draft.about.annotation(DRAFT_ID.into(), &place_on_page));
        saved.chain(draft).collect()
    }

    /// The text field takes the place of what is being edited.
    fn saved_to_show(&self) -> impl Iterator<Item = (ElementId, &SavedComment)> {
        let edited = self.draft.as_ref().and_then(|draft| match draft.purpose {
            Purpose::Edit { id, .. } => Some(id),
            Purpose::New | Purpose::ReplyTo(_) => None,
        });
        let saved = self.saved.iter().enumerate();
        saved
            .filter(move |(_, saved)| Some(saved.comment.id) != edited)
            .map(|(number, saved)| ((SAVED_ID, number).into(), saved))
    }

    /// What has no place between the code.
    fn show_on_everything(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let saved = self.saved_to_show();
        // One about a comment is shown with that.
        let saved = saved.filter(|(_, saved)| saved.comment.asks_about.is_none());
        let saved = saved.map(|(id, saved)| (id, &saved.about));
        let draft = self.draft_about().map(|about| (DRAFT_ID.into(), about));
        saved
            .chain(draft)
            .filter(|(_, about)| matches!(about, ShownAbout::Everything | ShownAbout::Page(_)))
            .map(|(id, _)| self.show(&id, cx))
            .collect()
    }

    /// Keeps comments with their code after edits above it.
    pub fn follow_code(&mut self, files: Vec<DiffFile>, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.files, files);
        if let Some(draft) = &mut self.draft {
            draft.about.follow_code(&before, &self.files);
        }
        for saved in &mut self.saved {
            saved.about.follow_code(&before, &self.files);
            places::follow_code(&mut saved.places, &before, &self.files);
        }
        for discussion in &mut self.discussions {
            discussion.follow_code(&before, &self.files);
        }
        self.save_lines(cx);
    }

    /// An agent has to hear the lines as they are now. If this fails, it still has the code.
    fn save_lines(&mut self, cx: &mut Context<Self>) {
        let mut moves = Vec::new();
        for saved in &mut self.saved {
            let (Some(shown), Some(place)) = (saved.about.line(), saved.comment.about.lines())
            else {
                continue;
            };
            let line = shown.position.line();
            let last_line = saved.line_being_saved.unwrap_or(place.line);
            // Old lines only move with another base, which says nothing about the comment.
            if line != last_line && place.side != Side::Old {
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
        if let About::Lines(place) = &mut saved.comment.about
            && is_saved
        {
            place.line = line;
        }
        // It can have moved again in the meantime.
        if saved.line_being_saved == Some(line) {
            saved.line_being_saved = None;
        }
    }

    pub fn start_on_lines(
        &mut self,
        first: &DiffLinePosition,
        last: DiffLinePosition,
        files: &[DiffFile],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = CommentedLine::at(last, files).starting_at(first);
        self.start(ShownAbout::Line(line), Purpose::New, window, cx);
    }

    pub fn start_on_file(
        &mut self,
        path: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start(ShownAbout::File(path), Purpose::New, window, cx);
    }

    pub fn start_on_everything(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start(ShownAbout::Everything, Purpose::New, window, cx);
    }

    /// With text that the user can still change. Without a path it is about everything.
    pub fn start_with_text(
        &mut self,
        path: Option<SharedString>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_writing = self.is_writing(cx);
        let about = path.map_or(ShownAbout::Everything, ShownAbout::File);
        self.start(about, Purpose::New, window, cx);
        if let Some(draft) = self.draft.as_ref().filter(|_| !is_writing) {
            draft.input.update(cx, |input, cx| {
                let end = text.len();
                input.set_value(text, window, cx);
                // The user goes on writing after it.
                input.set_selected_range(end..end, cx);
            });
        }
    }

    pub fn start_on_page(&mut self, place: PagePlace, window: &mut Window, cx: &mut Context<Self>) {
        self.start(ShownAbout::Page(place), Purpose::New, window, cx);
    }

    fn reply(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let answered = self.saved.iter().find(|saved| saved.comment.id == id);
        if let Some(about) = answered.map(|saved| saved.about.clone()) {
            self.start(about, Purpose::ReplyTo(id), window, cx);
        }
    }

    fn edit(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.saved.iter().find(|saved| saved.comment.id == id);
        let Some((about, text)) = saved.map(|saved| (saved.about.clone(), &saved.comment.text))
        else {
            return;
        };
        let text_before = text.clone();
        self.start(about, Purpose::Edit { id, text_before }, window, cx);
    }

    fn start(
        &mut self,
        about: ShownAbout,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_writing = self.is_writing(cx);
        if let Some(draft) = &mut self.draft {
            if draft.is_saving {
                return;
            }
            let is_edit = |purpose: &Purpose| matches!(purpose, Purpose::Edit { .. });
            let has_edit = is_edit(&draft.purpose) || is_edit(&purpose);
            if is_writing || !has_edit {
                draft.input.update(cx, |input, cx| input.focus(window, cx));
                if has_edit {
                    self.ask_to_save(cx);
                    return;
                }
                // Text that was already typed moves along to the new place.
                draft.about = about;
                draft.purpose = purpose;
                cx.notify();
                return;
            }
        }

        let input = cx.new(|cx| {
            let input = TextareaState::new(window, cx);
            input
                .auto_grow(1, MOST_LINES_IN_FIELD)
                .submit_on_enter(true)
                .placeholder(t!("comment.placeholder").to_string())
        });
        input.update(cx, |input, cx| {
            if let Purpose::Edit { text_before, .. } = &purpose {
                input.insert(text_before.clone(), window, cx);
            }
            input.focus(window, cx);
        });
        let events = cx.subscribe(&input, |comments, _, event, cx| match event {
            InputEvent::PressEnter { secondary, .. } => comments.save(*secondary, cx),
            InputEvent::Change => comments.forget_warnings(cx),
            InputEvent::Focus | InputEvent::Blur => {}
        });
        self.draft = Some(Draft {
            about,
            purpose,
            input,
            is_saving: false,
            has_tried_to_cancel: false,
            has_tried_to_leave: false,
            _events: events,
        });
        cx.notify();
    }

    pub fn counts(&self) -> CommentCounts {
        CommentCounts::of(&self.history)
    }

    pub fn pull_request(&self) -> Option<&SharedString> {
        self.pull_request.as_ref()
    }

    /// What the user can say to an agent that doesn't know about the comments yet.
    pub fn request_for_agent(&self) -> String {
        let request = match &self.pull_request {
            Some(link) => t!("review.request_to_check", link = link, folder = self.folder),
            None => t!("comment.request"),
        };
        request.to_string()
    }

    pub fn asks_to_end_pull_request(&self) -> bool {
        self.asks_to_end_pull_request
    }

    /// The answer is no.
    pub fn keep_pull_request_review(&mut self, cx: &mut Context<Self>) {
        self.asks_to_end_pull_request = false;
        cx.notify();
    }

    /// Shows the question first, because from then on an agent changes the code for a comment.
    pub fn ask_to_end_pull_request_review(&mut self, cx: &mut Context<Self>) {
        self.asks_to_end_pull_request = true;
        cx.notify();
    }

    pub fn end_pull_request_review(&mut self, cx: &mut Context<Self>) {
        self.change_saved(
            |saved_in| saved_in.store.end_pull_request_review(&saved_in.worktree),
            |_, _, _| {},
            cx,
        );
    }

    /// Asks an agent for something that changes no code, for the user and without the text field.
    /// `asks_about` is null when it is not about a comment.
    pub fn send(&mut self, text: String, asks_about: Option<i64>, cx: &mut Context<Self>) {
        self.sending.push(Request {
            text: text.clone(),
            asks_about,
        });
        cx.notify();
        self.change_saved(
            move |saved_in| saved_in.add_request(&text, asks_about),
            // They are saved in the same order.
            |comments, _, _| {
                comments.sending.remove(0);
            },
            cx,
        );
    }

    /// For a line that the user did not click on. `finish` gets the number of the comment, or null when it was not
    /// saved.
    pub fn send_on_line(
        &self,
        place: CommentPlace,
        text: String,
        finish: impl FnOnce(Option<i64>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let starts_work = self.pull_request.is_none() && !self.has_agent_work();
        self.change_saved(
            move |saved_in| saved_in.add(&About::Lines(place), &text, false),
            move |_, saved, cx| {
                tell_sent(saved.is_some() && starts_work, cx);
                finish(saved, cx);
            },
            cx,
        );
    }

    /// What agents were asked about comments, by the number of that comment. The last one when there are more.
    pub fn requests(&self) -> BTreeMap<i64, Comment> {
        let here = self.history.iter().filter(|one| self.code.has(one));
        let open = here.filter(|one| !one.is_closed);
        open.filter_map(|one| Some((one.asks_about?, one.clone())))
            .collect()
    }

    /// The comments about which something is asked that is not saved yet.
    pub fn sending_about(&self) -> impl Iterator<Item = i64> {
        self.sending.iter().filter_map(|request| request.asks_about)
    }

    /// Closes everything that was asked about a comment, whether an agent did it or not.
    pub fn take_back(&self, asked_about: i64, cx: &mut Context<Self>) {
        let here = self.history.iter().filter(|one| self.code.has(one));
        let open = here.filter(|one| one.asks_about == Some(asked_about) && !one.is_closed);
        for id in open.map(|one| one.id) {
            let close = move |saved_in: &mut SavedIn| saved_in.store.close(id);
            self.change_saved(close, |_, _, _| {}, cx);
        }
    }

    /// Closes what the user asked with a button, once it is done. Its text is for the agent, and can have more after it.
    pub fn close_done(&self, request: &str, cx: &mut Context<Self>) {
        let done = |one: &&Comment| {
            one.text.starts_with(request)
                && !one.is_closed
                && one.handled_at.is_some()
                && !one.needs_user
        };
        let mut here = self.history.iter().filter(|one| self.code.has(one));
        if let Some(id) = here.find(done).map(|one| one.id) {
            let close = move |saved_in: &mut SavedIn| saved_in.store.close(id);
            self.change_saved(close, |_, _, _| {}, cx);
        }
    }

    /// Whether an agent still has to do something that starts with this.
    pub fn is_waiting_for(&self, text: &str) -> bool {
        let mut here = self.history.iter().filter(|one| self.code.has(one));
        self.sending.iter().any(|one| one.text.starts_with(text))
            || here
                .any(|one| one.text.starts_with(text) && !one.is_closed && one.handled_at.is_none())
    }

    pub fn send_held(&self, cx: &mut Context<Self>) {
        let mut held = self.history.iter().filter(|comment| comment.is_held);
        let has_new = held.any(|comment| comment.earlier.is_empty());
        let starts_work = has_new && !self.has_agent_work();
        self.change_saved(
            |saved_in| saved_in.store.send_held(&saved_in.worktree),
            move |_, saved, cx| tell_sent(saved.is_some() && starts_work, cx),
            cx,
        );
    }

    /// Whether an agent still has a comment on this code to handle.
    fn has_agent_work(&self) -> bool {
        let here = self.history.iter();
        let here = here.filter(|comment| self.code.has(comment));
        CommentCounts::of(here).waiting > 0
    }

    /// Shows what was saved, or why it wasn't. `finish` goes first, and gets null when it wasn't.
    fn change_saved<Saved: Send + 'static>(
        &self,
        change: impl FnOnce(&mut SavedIn) -> Result<Saved, CommentError> + Send + 'static,
        finish: impl FnOnce(&mut Self, Option<Saved>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let changing = self
            .store
            .run(move |saved_in| change(saved_in).map(|saved| (saved, saved_in.read())));
        cx.spawn(async move |comments, cx| {
            let changed = changing.await;
            let _ = comments.update(cx, |comments, cx| match changed {
                Ok((saved, history)) => {
                    finish(comments, Some(saved), cx);
                    comments.show_history(history, cx);
                }
                Err(error) => {
                    finish(comments, None, cx);
                    let text = t!("comment.not_saved", reason = error.text()).to_string();
                    comments.problem = Some(text.into());
                    cx.notify();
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
        let (purpose, about) = (draft.purpose.clone(), draft.about.to_save());
        // A reply goes on with what the agent did, which the user may not have read yet.
        let is_new = matches!(purpose, Purpose::New);
        let is_sent = !is_held && self.pull_request.is_none() && is_new;
        let starts_work = is_sent && !self.has_agent_work();
        self.change_saved(
            move |saved_in| match purpose {
                Purpose::New => saved_in.add(&about, &text, is_held).map(|_| ()),
                Purpose::ReplyTo(id) => saved_in.store.reply(id, &text, is_held),
                // It stays held or sent, as it was.
                Purpose::Edit { id, .. } => saved_in.store.edit(id, &text),
            },
            move |comments, saved, cx| {
                match &mut comments.draft {
                    Some(draft) if saved.is_none() => draft.is_saving = false,
                    _ => comments.draft = None,
                }
                tell_sent(saved.is_some() && starts_work, cx);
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
            move |comments, saved, _| match change {
                _ if saved.is_none() => {}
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
        let card = div()
            .mx_4()
            .my_1()
            .p_2p5()
            .max_w(rems(WIDEST_CARD_REMS))
            .rounded(cx.theme().radius_lg)
            .font_family(cx.theme().font_family.clone())
            .text_sm();
        let content = match (id, &self.draft) {
            (ElementId::NamedInteger(_, number), _) => {
                let saved = &self.saved[*number as usize];
                let comment = &saved.comment;
                if self.closed.contains(&comment.id) {
                    show_closed(comment, cx)
                } else {
                    let request = self.request_for_agent();
                    show_saved(
                        saved,
                        self.session,
                        &request,
                        self.way_to_remember(comment),
                        cx,
                    )
                }
            }
            (_, Some(draft)) => self.show_draft(draft, cx),
            (_, None) => return div().into_any_element(),
        };
        card.bg(cx.theme().muted)
            .flex()
            .flex_col()
            .gap_2()
            .child(content)
            .into_any_element()
    }

    /// Null when it is not about code, or when the user is remembering it.
    fn way_to_remember(&self, comment: &Comment) -> Option<WayToRemember> {
        let remember = self.remember.as_ref()?;
        comment.about.path()?;
        match self.remembering.get(&comment.id) {
            Some(Remembering::Busy) => None,
            Some(Remembering::Done) => Some(WayToRemember::Done),
            None => Some(WayToRemember::Offered(remember.clone())),
        }
    }

    #[cfg(test)]
    pub fn offers_to_remember(&self, id: i64) -> bool {
        let comment = self.find(id);
        let way = comment.and_then(|comment| self.way_to_remember(comment));
        matches!(way, Some(WayToRemember::Offered(_)))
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
            .child(Textarea::new(&draft.input).disabled(draft.is_saving))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .children(self.show_ways_to_save(&draft.purpose, cx))
                    .child(cancel),
            )
            .into_any_element()
    }

    /// Always in the same place. The first one is also what Enter does, and the second one Ctrl+Enter.
    fn show_ways_to_save(&self, purpose: &Purpose, cx: &Context<Self>) -> Vec<Button> {
        let only_reason = match purpose {
            Purpose::Edit { .. } => Some(t!("comment.save_edit_reason")),
            _ if self.pull_request.is_some() => Some(t!("comment.save_reason")),
            Purpose::New | Purpose::ReplyTo(_) => None,
        };
        if let Some(reason) = only_reason {
            let save = Button::new("save-comment")
                .primary()
                .small()
                .label(t!("comment.save").to_string())
                .tooltip(reason.to_string())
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

fn tell_sent(starts_work: bool, cx: &mut Context<Comments>) {
    if starts_work {
        cx.emit(CommentsSent);
    }
}

/// The comments on all changes together, with the one that is being written.
#[derive(IntoElement)]
pub struct CommentsOnEverything(pub Entity<Comments>);

impl RenderOnce for CommentsOnEverything {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let comments = self
            .0
            .update(cx, |comments, cx| comments.show_on_everything(cx));
        div().flex().flex_col().children(comments)
    }
}

/// The page, which version of it, and how wide it was.
pub fn text_for_page(place: &PagePlace) -> String {
    let version = match place.side {
        Side::Old => t!("preview.before"),
        Side::New => t!("preview.now"),
    };
    let width = t!("comment.page_width", width = place.width);
    format!("{} · {version} · {width}", place.page)
}

/// What happened to a comment, and how long ago. It stands out when nothing more happens without the user.
/// `request` is for an agent that doesn't know about it.
pub fn show_comment_status(
    comment: &Comment,
    session: Option<SessionStatus>,
    request: &str,
    cx: &App,
) -> Div {
    let (text, needs_user) = text_for_status(comment, session);
    let color = if needs_user {
        cx.theme().warning
    } else {
        cx.theme().muted_foreground
    };
    let copy = waits_for_a_word(comment, session).then(|| {
        let request = request.to_owned();
        Button::new(("copy-request", comment.id as usize))
            .link()
            .xsmall()
            .label(t!("comment.copy_request").to_string())
            .tooltip(request.clone())
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(request.clone()));
            })
    });
    div()
        .flex()
        .flex_wrap()
        .flex_1()
        .min_w_0()
        .gap_x_2()
        .child(div().min_w_0().text_color(color).child(text))
        .children(copy)
}

/// No agent will look at it by itself, or Offleash can't know whether one does.
fn waits_for_a_word(comment: &Comment, session: Option<SessionStatus>) -> bool {
    comment.can_be_edited()
        && !comment.is_held
        && matches!(session, None | Some(SessionStatus::Stopped))
}

/// Also says whether it needs the user. `session` is what the one that gets the comment does.
fn text_for_status(comment: &Comment, session: Option<SessionStatus>) -> (String, bool) {
    let now = SystemTime::now();
    let age = |moment| text_for_age(Some(moment), now);
    let (text, needs_user) = match (comment.handled_at, comment.sent_at, session) {
        (Some(handled_at), ..) if comment.needs_user => {
            (t!("comment.needs_user", age = age(handled_at)), true)
        }
        (Some(handled_at), ..) => (t!("comment.handled", age = age(handled_at)), false),
        _ if comment.is_held => (t!("comment.held"), false),
        (None, Some(sent_at), _) => (t!("comment.seen", age = age(sent_at)), false),
        (None, None, Some(SessionStatus::Stopped)) => (t!("comment.agent_stopped"), true),
        (None, None, Some(SessionStatus::Closed)) => (t!("comment.session_closed"), true),
        (None, None, None) => (t!("comment.ask_agent"), false),
        (None, None, _) => (t!("comment.not_seen"), false),
    };
    (text.to_string(), needs_user)
}

/// What the user and an agent said to each other, in that order. `show_below` adds something to an answer, counted from 0.
pub fn show_conversation(
    comment: &Comment,
    show_below: impl Fn(usize) -> Option<Div>,
    cx: &App,
) -> Vec<AnyElement> {
    let earlier = comment.earlier.iter();
    let quiet = cx.theme().border;
    let earlier = earlier.map(|exchange| (&exchange.text, Some(&exchange.answer), quiet));
    let last_color = if comment.needs_user {
        cx.theme().warning
    } else {
        quiet
    };
    let last = (&comment.text, comment.answer.as_ref(), last_color);
    let mut parts = Vec::new();
    for (number, (text, answer, color)) in earlier.chain([last]).enumerate() {
        parts.push(div().child(text.clone()).into_any_element());
        parts.extend(answer.map(|answer| show_answer(answer.clone(), color).into_any_element()));
        parts.extend(show_below(number).map(IntoElement::into_any_element));
    }
    parts
}

/// What an agent did about a comment, set apart from what the user wrote.
fn show_answer(answer: String, color: Hsla) -> impl IntoElement {
    div().pl_2().border_l_2().border_color(color).child(answer)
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
    let closed = if comment.is_held {
        t!("comment.deleted")
    } else {
        t!("comment.closed")
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().child(closed.to_string()))
        .child(undo)
        .into_any_element()
}

fn show_saved(
    saved: &SavedComment,
    session: Option<SessionStatus>,
    request: &str,
    remember: Option<WayToRemember>,
    cx: &Context<Comments>,
) -> AnyElement {
    let comment = &saved.comment;
    let id = comment.id;
    let number = id as usize;
    let can_edit = comment.can_be_edited();
    // Whoever can still change it wants that more often.
    let close = (!can_edit).then(|| {
        Button::new(("close-comment", number))
            .ghost()
            .small()
            .label(close_text(comment))
            .on_click(cx.listener(move |comments, _, _, cx| {
                comments.change(id, CommentChange::Close, cx);
            }))
    });
    let reply = comment.answer.as_ref().map(|_| {
        Button::new(("reply-to-comment", number))
            .ghost()
            .small()
            .label(t!("comment.reply").to_string())
            .on_click(cx.listener(move |comments, _, window, cx| {
                comments.reply(id, window, cx);
            }))
    });
    let edit = can_edit.then(|| {
        Button::new(("edit-comment", number))
            .ghost()
            .small()
            .label(t!("comment.edit").to_string())
            .on_click(cx.listener(move |comments, _, window, cx| {
                comments.edit(id, window, cx);
            }))
    });
    let remembered = matches!(&remember, Some(WayToRemember::Done)).then(|| {
        let quiet = div().text_color(cx.theme().muted_foreground);
        quiet.child(t!("comment.remembered").to_string())
    });
    let place = comment.about.lines();
    let place = place.filter(|place| place.lines_above > 0);
    let lines = place.map(|place| {
        let first = place.line.saturating_sub(place.lines_above).max(1);
        t!("comment.lines", first = first, last = place.line).to_string()
    });
    let page = comment.about.page();
    let page = page.map(|place| format!("{} {}", text_for_page(place), place.element));
    let place = lines.or(page).map(|text| {
        let quiet = cx.theme().muted_foreground;
        div().truncate().text_color(quiet).child(text)
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .children(place)
        .children(show_conversation(
            comment,
            |answer| show_places(id, &saved.places, answer, cx),
            cx,
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(show_comment_status(comment, session, request, cx))
                .children(remembered)
                .children(edit)
                .children(reply)
                .children(close)
                .children(show_rest(id, Rest::of(comment, remember), cx)),
        )
        .into_any_element()
}

/// What is in the menu of a comment.
struct Rest {
    remember: Option<Remember>,
    link: Option<String>,
    /// Null when it has a button.
    close: Option<String>,
}

impl Rest {
    fn of(comment: &Comment, remember: Option<WayToRemember>) -> Self {
        let link = comment.answer.as_deref().and_then(find_link);
        Self {
            remember: match remember {
                Some(WayToRemember::Offered(remember)) => Some(remember),
                Some(WayToRemember::Done) | None => None,
            },
            link: link.map(str::to_owned),
            close: comment.can_be_edited().then(|| close_text(comment)),
        }
    }
}

/// One that was never sent asks nothing of anyone.
pub fn close_text(comment: &Comment) -> String {
    let text = if comment.is_held {
        t!("comment.delete")
    } else {
        t!("comment.close")
    };
    text.to_string()
}

/// Null when there is nothing in it.
fn show_rest(id: i64, rest: Rest, cx: &Context<Comments>) -> Option<AnyElement> {
    let Rest {
        remember,
        link,
        close,
    } = rest;
    if remember.is_none() && link.is_none() && close.is_none() {
        return None;
    }
    let comments = cx.entity();
    let more = show_more(("more for comment", id as usize));
    let more = more.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
        let remember = remember.clone().map(|remember| {
            let item = PopupMenuItem::new(t!("comment.remember").to_string());
            item.on_click(move |_, window, cx| remember(id, window, cx))
        });
        let open = link
            .clone()
            .map(|link| PopupMenuItem::link(t!("comment.open_link").to_string(), link));
        let close = close.as_ref().map(|text| {
            menu_item(text, &comments, move |comments, _, cx| {
                comments.change(id, CommentChange::Close, cx);
            })
        });
        let items = [remember, open, close].into_iter().flatten();
        items.fold(menu, |menu, item| menu.item(item))
    });
    Some(more.into_any_element())
}

impl From<Comment> for SavedComment {
    fn from(comment: Comment) -> Self {
        Self {
            about: ShownAbout::from(&comment.about),
            comment,
            places: Vec::new(),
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
    use offleash_core::discussions::Discussions;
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
    fn a_comment_that_waits_for_the_user_says_so() {
        let comment = |sent_at, handled_at, is_held, needs_user| Comment {
            id: 1,
            commit: String::new(),
            branch: None,
            about: About::Everything,
            earlier: Vec::new(),
            text: "Why?".to_owned(),
            is_held,
            is_request: false,
            asks_about: None,
            written_at: SystemTime::now(),
            sent_at,
            handled_at,
            answer: None,
            places: Vec::new(),
            needs_user,
            is_closed: false,
        };
        let now = Some(SystemTime::now());
        let new = comment(None, None, false, false);
        let held = comment(None, None, true, false);
        let seen = comment(now, None, false, false);
        let done = comment(now, now, false, false);
        let doubted = comment(now, now, false, true);

        for (comment, session, text, needs_user) in [
            (&new, None, &*t!("comment.ask_agent"), false),
            (&new, Some(SessionStatus::Waiting), "Sent", false),
            (
                &new,
                Some(SessionStatus::Stopped),
                &*t!("comment.agent_stopped"),
                true,
            ),
            (
                &new,
                Some(SessionStatus::Closed),
                &*t!("comment.session_closed"),
                true,
            ),
            (&held, Some(SessionStatus::Closed), "Draft", false),
            (&seen, Some(SessionStatus::Stopped), "Seen just now", false),
            (&done, None, "Handled just now", false),
            (&doubted, None, "Needs you, answered just now", true),
        ] {
            let shown = text_for_status(comment, session);
            assert_eq!(shown, (text.to_owned(), needs_user));
        }
        assert!(waits_for_a_word(&new, None));
        assert!(waits_for_a_word(&new, Some(SessionStatus::Stopped)));
        assert!(!waits_for_a_word(&new, Some(SessionStatus::Waiting)));
        assert!(!waits_for_a_word(&held, None));
        assert!(!waits_for_a_word(&seen, None));
    }

    #[gpui_kit::test]
    fn an_edit_starts_with_the_old_text_and_never_pushes_away_other_text(cx: &mut TestAppContext) {
        let data = TempDir::new().unwrap();
        let (comments, cx) = comments_in_a_window(&data, cx);
        start_draft(&comments, cx);
        type_text(&comments, "Why?", cx);
        comments.update(cx, |comments, cx| comments.save(true, cx));
        cx.run_until_parked();
        let edit = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                comments.update(cx, |comments, cx| comments.edit(1, window, cx))
            });
        };
        let saved = |cx: &mut VisualTestContext| {
            comments.read_with(cx, |comments, _| {
                let saved = &comments.saved[0].comment;
                (saved.text.clone(), saved.is_held)
            })
        };

        edit(cx);
        assert!(!comments.read_with(cx, |comments, cx| comments.is_writing(cx)));
        type_text(&comments, " Really", cx);
        start_draft(&comments, cx);
        comments.update(cx, |comments, cx| {
            assert!(comments.has_tried_to_leave());
            comments.save(false, cx);
        });
        cx.run_until_parked();
        assert_eq!(saved(cx), ("Why? Really".to_owned(), true));

        start_draft(&comments, cx);
        type_text(&comments, "Something new", cx);
        edit(cx);
        comments.update(cx, |comments, cx| {
            assert!(comments.has_tried_to_leave());
            comments.save(true, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            comments.read_with(cx, |comments, _| comments.saved.len()),
            2
        );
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
            assert!(comments.draft_about().is_none());
        });
    }

    #[gpui_kit::test]
    fn a_review_without_the_code_does_not_move_a_comment_back(cx: &mut TestAppContext) {
        let data = TempDir::new().unwrap();
        let about = About::Lines(CommentPlace {
            path: "a.txt".to_owned(),
            side: Side::New,
            line: 1,
            lines_above: 0,
            code: "save".to_owned(),
        });
        let comment = NewComment {
            commit: "",
            branch: None,
            about: &about,
            text: "Why?",
            is_held: false,
        };
        let store = saved_in(&data);
        store.store.add(&store.worktree, &comment).unwrap();
        let line_of = |comment: &Comment| comment.about.lines().unwrap().line;
        let line = || line_of(&store.store.read(&store.worktree).unwrap()[0]);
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
            comments.read_with(cx, |comments, _| line_of(&comments.saved[0].comment))
        };
        assert_eq!((shown(&with_code, cx), shown(&without_code, cx)), (2, 2));
    }

    const REFRESH_TIME: Duration = Duration::from_secs(1);

    fn saved_in(data: &TempDir) -> SavedIn {
        SavedIn {
            store: CommentStore::open(data.path()).unwrap(),
            discussions: Discussions::open(data.path()).unwrap(),
            worktree: WorktreeKey::find(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap(),
            root: PathBuf::new(),
            code: ShownCode {
                version: Version::Worktree,
                branch: None,
            },
            known_version: None,
            reads: 0,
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
            comments.update(cx, |comments, cx| {
                comments.start_on_lines(&line, line.clone(), &[], window, cx)
            });
        });
    }

    fn type_text(comments: &Entity<Comments>, text: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            let input = comments.read(cx).draft.as_ref().unwrap().input.clone();
            input.update(cx, |input, cx| input.insert(text.to_owned(), window, cx));
        });
    }
}
