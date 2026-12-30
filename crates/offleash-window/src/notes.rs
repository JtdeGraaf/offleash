//! What the user asked to change before, in the changes of a review: where a note finds something, and the form to remember
//! a comment.

mod cards;
mod check;
mod form;
mod list;
mod saved;

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use gpui_kit::component::diff::{DiffLinePosition, DiffSide};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, Focusable as _, SharedString,
    Subscription, Task, WeakEntity, Window,
};
use offleash_core::changes::FileChange;
use offleash_core::comments::{Comment, CommentPlace, Side};
use offleash_core::database::DatabaseError;
use offleash_core::look::Source;
use offleash_core::notes::{
    NewNote, Note, NoteMatch, NoteStore, NotesInChanges, Proposal, WrittenPattern,
};
use offleash_core::settings::NoteSettings;
use offleash_core::version::Version;
use rust_i18n::t;

use crate::background::BackgroundStore;
use crate::comments::Comments;
use crate::notes::form::{FormEvent, NoteForm, TriedOn};
pub use crate::notes::list::{ListLeft, NoteList};
use crate::notes::saved::{LookedAt, SavedNotes};
use crate::time::text_for_age;

/// The notes that count for the changes of a review.
pub struct ReviewNotes {
    saved: BackgroundStore<SavedNotes>,
    comments: Entity<Comments>,
    root: PathBuf,
    version: Version,
    settings: NoteSettings,
    /// Null until they are read.
    found: Option<NotesInChanges>,
    open: Option<OpenForm>,
    /// The matches of which the user wants to see more.
    unfolded: HashSet<(MatchKey, Fold)>,
    /// Whether this pattern is right, after code was fine a few times.
    doubted: Option<Doubted>,
    problem: Option<String>,
    _refreshing: Task<()>,
    _following_comments: Subscription,
}

struct OpenForm {
    about: FormAbout,
    form: Entity<NoteForm>,
    _events: Subscription,
}

#[derive(Clone)]
enum FormAbout {
    /// By its number.
    Comment(i64),
    Note(i64, DiffLinePosition),
}

struct Doubted {
    note: i64,
    /// Where the user said it the last time.
    place: DiffLinePosition,
    has_tried_to_delete: bool,
}

/// The note, the path and the code. An edit above it changes the line, but not this.
type MatchKey = (i64, String, String);

fn key_of(found: &NoteMatch) -> MatchKey {
    (found.note, found.path.clone(), found.code.clone())
}

/// What is out of sight at first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Fold {
    /// One that doesn't fit, according to an agent.
    Whole,
    EarlierFix,
}

#[derive(Clone)]
pub enum NotesEvent {
    LineChosen(DiffLinePosition),
    /// By its number.
    CommentChosen(i64),
    FormClosed,
    /// Something went wrong.
    Told(String),
}

impl EventEmitter<NotesEvent> for ReviewNotes {}

fn position_of(found: &NoteMatch) -> DiffLinePosition {
    DiffLinePosition::new(found.path.clone(), DiffSide::Modified, found.line)
}

/// For an agent. The number tells for which comment it is.
fn request_for(comment: i64) -> String {
    t!("notes.request", id = comment).to_string()
}

impl ReviewNotes {
    pub fn new(
        source: &Source,
        changes: &[FileChange],
        settings: NoteSettings,
        refresh_time: Duration,
        comments: Entity<Comments>,
        cx: &mut Context<Self>,
    ) -> Self {
        let notes = cx.weak_entity();
        comments.update(cx, |comments, _| {
            comments.offer_to_remember(move |id, window, cx| {
                let _ = notes.update(cx, |notes, cx| notes.open_for_comment(id, window, cx));
            });
        });
        let refreshing = cx.spawn(async move |notes: WeakEntity<Self>, cx| {
            loop {
                let reading =
                    notes.update(cx, |notes, _| notes.saved.run(SavedNotes::read_changed));
                let Ok(reading) = reading else {
                    return;
                };
                let read = reading.await;
                let shown = notes.update(cx, |notes, cx| match read {
                    Ok(None) => {}
                    Ok(Some(found)) => notes.show_found(found, cx),
                    Err(problem) => notes.tell(problem, cx),
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(refresh_time).await;
            }
        });
        Self {
            saved: BackgroundStore::new(SavedNotes::new(source, changes), cx),
            _following_comments: cx.observe(&comments, |notes, _, cx| notes.close_requests(cx)),
            comments,
            root: source.root.clone(),
            version: source.version.clone(),
            settings,
            found: None,
            open: None,
            unfolded: HashSet::new(),
            doubted: None,
            problem: None,
            _refreshing: refreshing,
        }
    }

    pub fn follow_code(&mut self, changes: &[FileChange], cx: &mut Context<Self>) {
        let changes = changes.to_vec();
        let reading = self.saved.run(move |saved| {
            saved.follow_code(changes);
            saved.read_changed()
        });
        cx.spawn(async move |notes, cx| {
            // After a mistake it is read again soon.
            if let Ok(Some(found)) = reading.await {
                let _ = notes.update(cx, |notes, cx| notes.show_found(found, cx));
            }
        })
        .detach();
    }

    /// Whether the keys go to the form.
    pub fn is_typing(&self, window: &Window, cx: &App) -> bool {
        let open = self.open.as_ref();
        open.is_some_and(|open| open.form.focus_handle(cx).contains_focused(window, cx))
    }

    fn show_found(&mut self, found: NotesInChanges, cx: &mut Context<Self>) {
        cx.notify();
        self.problem = None;
        if let Some(open) = &self.open
            && let FormAbout::Comment(id) = open.about
            && let Some(proposal) = find_proposal(&found, id)
            && self.proposal_for(id) != Some(proposal)
        {
            let pattern = proposal.pattern.clone();
            open.form.update(cx, |form, cx| form.propose(pattern, cx));
        }
        self.found = Some(found);
        self.close_requests(cx);
    }

    /// The same problem is told once, not each time it is tried again.
    fn tell(&mut self, problem: String, cx: &mut Context<Self>) {
        if self.problem.as_ref() != Some(&problem) {
            self.problem = Some(problem.clone());
            cx.emit(NotesEvent::Told(
                t!("notes.not_read", reason = problem).to_string(),
            ));
        }
    }

    fn find_note(&self, id: i64) -> Option<&Note> {
        self.found.as_ref()?.find_note(id)
    }

    fn proposal_for(&self, comment: i64) -> Option<&Proposal> {
        find_proposal(self.found.as_ref()?, comment)
    }

    /// What the user asked with a button is of no use to them once an agent did it.
    fn close_requests(&self, cx: &mut Context<Self>) {
        let proposals = self.found.iter().flat_map(|found| &found.proposals);
        for proposal in proposals {
            let request = request_for(proposal.comment);
            self.comments
                .update(cx, |comments, cx| comments.close_done(&request, cx));
        }
    }

    fn change(
        &self,
        change: impl FnOnce(&mut NoteStore, &str) -> Result<(), DatabaseError> + Send + 'static,
        finish: impl FnOnce(&mut Self, Result<(), String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let changing = self.saved.run(move |saved| saved.change(change));
        cx.spawn(async move |notes, cx| {
            let changed = changing.await;
            let _ = notes.update(cx, |notes, cx| {
                let result = changed.map(|found| notes.show_found(found, cx));
                finish(notes, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// For a change with a button of its own.
    fn tell_not_saved(&mut self, saved: Result<(), String>, cx: &mut Context<Self>) {
        if let Err(problem) = saved {
            let text = t!("notes.not_saved", reason = problem).to_string();
            cx.emit(NotesEvent::Told(text));
        }
    }

    fn open_for_comment(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(comment) = self.comments.read(cx).find(id).cloned() else {
            return;
        };
        if let Some(open) = &self.open
            && matches!(open.about, FormAbout::Comment(shown) if shown == id)
        {
            return;
        }
        let looked_at = comment.clone();
        let looking = self.saved.run(move |saved| saved.look_at(&looked_at));
        cx.spawn_in(window, async move |notes, cx| {
            let looked = looking.await;
            let _ = notes.update_in(cx, |notes, window, cx| match looked {
                Ok(looked) => notes.start_on_comment(&comment, looked, window, cx),
                Err(problem) => notes.tell_not_saved(Err(problem), cx),
            });
        })
        .detach();
    }

    fn start_on_comment(
        &mut self,
        comment: &Comment,
        looked: LookedAt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = comment.id;
        let proposal = self.proposal_for(id).cloned();
        let same = looked.same.and_then(|same| self.find_note(same)).cloned();
        let has_agent =
            self.version == Version::Worktree && self.comments.read(cx).pull_request().is_none();
        let asks_agent = proposal.is_none() && same.is_none() && has_agent;
        let hint = match (&proposal, &same) {
            (Some(_), _) => t!("notes.proposed"),
            (None, Some(note)) => t!("notes.same", text = note.text),
            (None, None) if asks_agent => t!("notes.agent_asked"),
            (None, None) => t!("notes.write_yourself"),
        };
        let note = NewNote {
            text: comment.text.clone(),
            pattern: proposal.map_or_else(
                || WrittenPattern {
                    code: String::new(),
                    files: files_like(comment.about.path().unwrap_or_default()),
                },
                |proposal| proposal.pattern,
            ),
            repository: Some(looked.repository),
        };
        let tried_on = TriedOn {
            root: self.root.clone(),
            version: self.version.clone(),
            commented: looked.commented,
            most_found: self.settings.most_found,
        };
        self.open_form(
            FormAbout::Comment(id),
            note,
            hint.to_string(),
            tried_on,
            window,
            cx,
        );
        if let (Some(open), Some(same)) = (&self.open, same) {
            open.form
                .update(cx, |form, cx| form.offer_same(same.id, cx));
        }
        if asks_agent {
            let request = request_for(id);
            self.comments.update(cx, |comments, cx| {
                if !comments.is_waiting_for(&request) {
                    comments.send(request, cx);
                }
            });
        }
    }

    fn open_form(
        &mut self,
        about: FormAbout,
        note: NewNote,
        hint: String,
        tried_on: TriedOn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_saved = matches!(about, FormAbout::Note(..));
        let form = cx.new(|cx| {
            let mut form = NoteForm::new(note, is_saved, window, cx);
            form.tell(hint, cx);
            form.try_on(tried_on, cx);
            form
        });
        let events = cx.subscribe(&form, |notes, _, event, cx| notes.finish_form(event, cx));
        self.open = Some(OpenForm {
            about,
            form,
            _events: events,
        });
        cx.notify();
    }

    fn change_note(
        &mut self,
        id: i64,
        place: DiffLinePosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(note) = self.find_note(id) else {
            return;
        };
        let note = NewNote {
            text: note.text.clone(),
            pattern: note.pattern.clone(),
            repository: note.repository.clone(),
        };
        let tried_on = TriedOn {
            root: self.root.clone(),
            version: self.version.clone(),
            commented: None,
            most_found: self.settings.most_found,
        };
        self.doubted = None;
        let hint = t!("notes.change_hint").to_string();
        let about = FormAbout::Note(id, place);
        self.open_form(about, note, hint, tried_on, window, cx);
    }

    fn finish_form(&mut self, event: &FormEvent, cx: &mut Context<Self>) {
        let Some(about) = self.open.as_ref().map(|open| open.about.clone()) else {
            return;
        };
        match (event, about) {
            (FormEvent::Saved(note), about) => {
                let note = note.clone();
                let save = move |store: &mut NoteStore, repository: &str| match about {
                    FormAbout::Comment(comment) => {
                        store.add(&note, comment, repository).map(|_| ())
                    }
                    FormAbout::Note(id, _) => store.edit(id, &note),
                };
                self.change(save, Self::close_saved_form, cx);
            }
            (FormEvent::SameChosen(note), FormAbout::Comment(comment)) => {
                let note = *note;
                let count = move |store: &mut NoteStore, repository: &str| {
                    store.ask_again(note, comment, repository)
                };
                self.change(count, Self::close_saved_form, cx);
            }
            (FormEvent::Closed, _) => self.close_form(cx),
            (FormEvent::Dropped, FormAbout::Comment(comment)) => {
                self.close_form(cx);
                self.drop_proposal(comment, cx);
            }
            (FormEvent::Dropped | FormEvent::SameChosen(_), FormAbout::Note(..)) => {
                self.close_form(cx);
            }
        }
    }

    fn drop_proposal(&mut self, comment: i64, cx: &mut Context<Self>) {
        self.take_back_request(comment, cx);
        let decline = move |store: &mut NoteStore, _: &str| store.decline(comment);
        self.change(decline, Self::tell_not_saved, cx);
    }

    /// What the user typed stays when it can't be saved.
    fn close_saved_form(&mut self, saved: Result<(), String>, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        if let Err(problem) = saved {
            let text = t!("notes.not_saved", reason = problem).to_string();
            open.form.update(cx, |form, cx| form.show_problem(text, cx));
            return;
        }
        if let FormAbout::Comment(comment) = open.about {
            self.take_back_request(comment, cx);
        }
        self.close_form(cx);
    }

    fn close_form(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.emit(NotesEvent::FormClosed);
        cx.notify();
    }

    fn take_back_request(&self, comment: i64, cx: &mut Context<Self>) {
        let request = request_for(comment);
        self.comments
            .update(cx, |comments, cx| comments.take_back(&request, cx));
    }

    fn say_fine(&mut self, found: NoteMatch, cx: &mut Context<Self>) {
        let (note, place) = (found.note, position_of(&found));
        let say = move |store: &mut NoteStore, repository: &str| store.say_fine(repository, &found);
        let most = self.settings.fine_before_asking;
        self.change(
            say,
            move |notes, saved, cx| {
                let count = notes.find_note(note).map_or(0, |note| note.fine_count);
                if saved.is_ok() && count >= most {
                    notes.doubted = Some(Doubted {
                        note,
                        place,
                        has_tried_to_delete: false,
                    });
                }
                notes.tell_not_saved(saved, cx);
            },
            cx,
        );
    }

    fn send_as_comment(&mut self, found: NoteMatch, cx: &mut Context<Self>) {
        let Some(text) = self.find_note(found.note).map(|note| note.text.clone()) else {
            return;
        };
        let place = CommentPlace {
            path: found.path,
            side: Side::New,
            line: found.line,
            lines_above: 0,
            code: found.code,
        };
        let (notes, note) = (cx.weak_entity(), found.note);
        let count = move |comment: i64, cx: &mut App| {
            // The comment is sent, also when the review is closed by now.
            let _ = notes.update(cx, |notes, cx| {
                let count = move |store: &mut NoteStore, repository: &str| {
                    store.ask_again(note, comment, repository)
                };
                notes.change(count, Self::tell_not_saved, cx);
            });
        };
        self.comments.update(cx, |comments, cx| {
            comments.send_on_line(place, text, count, cx)
        });
    }

    fn keep_doubted(&mut self, cx: &mut Context<Self>) {
        if let Some(doubted) = self.doubted.take() {
            let keep = move |store: &mut NoteStore, _: &str| store.keep(doubted.note);
            self.change(keep, Self::tell_not_saved, cx);
        }
    }

    /// It can't be brought back, so the first try only asks.
    fn delete_doubted(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        match &mut self.doubted {
            Some(doubted) if !doubted.has_tried_to_delete => doubted.has_tried_to_delete = true,
            Some(Doubted { note, .. }) => {
                let note = *note;
                self.doubted = None;
                let delete = move |store: &mut NoteStore, _: &str| store.delete(note);
                self.change(delete, Self::tell_not_saved, cx);
            }
            None => {}
        }
    }

    fn toggle(&mut self, found: &NoteMatch, fold: Fold, cx: &mut Context<Self>) {
        let key = (key_of(found), fold);
        if !self.unfolded.remove(&key) {
            self.unfolded.insert(key);
        }
        cx.notify();
    }

    fn is_unfolded(&self, found: &NoteMatch, fold: Fold) -> bool {
        self.unfolded.contains(&(key_of(found), fold))
    }
}

fn find_proposal(found: &NotesInChanges, comment: i64) -> Option<&Proposal> {
    let mut proposals = found.proposals.iter();
    proposals.find(|proposal| proposal.comment == comment)
}

/// Such as `*.java`. Empty for a file without an ending.
fn files_like(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or_default();
    match name.rsplit_once('.') {
        Some((_, ending)) => format!("*.{ending}"),
        None => String::new(),
    }
}

/// How often and when the user asked for it.
fn text_for_times(note: &Note) -> SharedString {
    let Some(last) = note.last_asked_at else {
        return SharedString::default();
    };
    let age = text_for_age(Some(last), SystemTime::now());
    let text = match note.times {
        1 => t!("notes.asked_once", age = age),
        times => t!("notes.asked", count = times, age = age),
    };
    text.to_string().into()
}
