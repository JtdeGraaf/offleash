//! What the user asked to change before, in the changes of a review: where a note finds something, and the form to remember
//! a comment.

mod cards;
mod check;
mod choice;
mod form;
mod list;
mod proposal;
mod saved;
mod tried;

use std::collections::{BTreeMap, HashSet};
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
    NewNote, Note, NoteMatch, NoteStore, NotesInChanges, Proposal, WrittenPattern, try_pattern,
};
use offleash_core::settings::NoteSettings;
use offleash_core::version::Version;
use rust_i18n::t;

use crate::background::{BackgroundStore, run_in_background};
use crate::comments::{Comments, Remembering};
use crate::error_text::ErrorText as _;
use crate::notes::form::{FirstField, FormEvent, NoteForm, TriedOn};
pub use crate::notes::list::{ListLeft, NoteList};
use crate::notes::proposal::{Asked, ProposalCard, ProposalEvent};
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
    /// What an agent wants to remember, by the number of the comment.
    proposed: BTreeMap<i64, Proposed>,
    /// What agents were asked about comments, by the number of that comment.
    requests: BTreeMap<i64, Comment>,
    /// The numbers of the requests that are done, with the proposals read since.
    known_answers: HashSet<i64>,
    /// What is being saved. A second click on the same does nothing.
    changing: HashSet<Work>,
    /// A note that finds the code of a comment that the user wants to remember.
    same: Option<SameNote>,
    /// The matches of which the user wants to see more.
    unfolded: HashSet<(MatchKey, Fold)>,
    /// The notes of which the start page shows each line.
    listed: HashSet<i64>,
    /// Whether this pattern is right, after code was fine a few times.
    doubted: Option<Doubted>,
    problem: Option<String>,
    _refreshing: Task<()>,
    _following_comments: Subscription,
}

struct Proposed {
    card: Entity<ProposalCard>,
    /// The one of which the card shows what it finds, or soon will.
    tried: Option<Proposal>,
    /// The number of the last request that this proposal came after.
    answers: Option<i64>,
    _events: Subscription,
}

/// By its number, or where it is.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Work {
    Comment(i64),
    Note(i64),
    Match(MatchKey),
}

#[derive(Clone, Copy)]
struct SameNote {
    comment: i64,
    note: i64,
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
    /// One of a note that is shown higher in the same file already.
    Repeated,
}

#[derive(Clone)]
pub enum NotesEvent {
    LineChosen(DiffLinePosition),
    /// By its number.
    CommentChosen(i64),
    /// The user wants to write the note for this comment.
    EditAsked(i64),
    FormClosed,
    /// Something went wrong.
    Told(String),
}

impl EventEmitter<NotesEvent> for ReviewNotes {}

fn position_of(found: &NoteMatch) -> DiffLinePosition {
    DiffLinePosition::new(found.path.clone(), DiffSide::Modified, found.line)
}

/// For an agent.
fn is_for_better(request: &Comment) -> bool {
    let better = t!("notes.request_better").to_string();
    request.text.contains(&better)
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
                let _ = notes.update(cx, |notes, cx| notes.remember(id, window, cx));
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
        cx.observe_self(|notes, cx| notes.show_remembering(cx))
            .detach();
        Self {
            saved: BackgroundStore::new(SavedNotes::new(source, changes), cx),
            _following_comments: cx.observe(&comments, |notes, _, cx| {
                notes.follow_comments(cx);
                cx.notify();
            }),
            comments,
            root: source.root.clone(),
            version: source.version.clone(),
            settings,
            found: None,
            open: None,
            proposed: BTreeMap::new(),
            requests: BTreeMap::new(),
            known_answers: HashSet::new(),
            changing: HashSet::new(),
            same: None,
            unfolded: HashSet::new(),
            listed: HashSet::new(),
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
        let mut cards = self
            .proposed
            .values()
            .map(|proposed| proposed.card.read(cx));
        open.is_some_and(|open| open.form.focus_handle(cx).contains_focused(window, cx))
            || cards.any(|card| card.is_typing(window, cx))
    }

    fn show_found(&mut self, found: NotesInChanges, cx: &mut Context<Self>) {
        cx.notify();
        self.problem = None;
        if let Some(open) = &self.open
            && let FormAbout::Comment(id) = open.about
            && let Some(proposal) = find_proposal(&found, id)
            && self.proposal_for(id) != Some(proposal)
        {
            open.form.update(cx, |form, cx| form.propose(proposal, cx));
        }
        self.follow_proposals(&found.proposals, cx);
        self.found = Some(found);
        self.show_requests(cx);
    }

    /// A card stays when its proposal does, with what the user typed in it.
    fn follow_proposals(&mut self, proposals: &[Proposal], cx: &mut Context<Self>) {
        self.proposed
            .retain(|comment, _| proposals.iter().any(|one| one.comment == *comment));
        for proposal in proposals {
            let id = proposal.comment;
            let request = self.requests.get(&id).map(|request| request.id);
            match self.proposed.get_mut(&id) {
                Some(shown) if shown.card.read(cx).proposal == *proposal => {}
                Some(shown) => {
                    shown.answers = request;
                    shown
                        .card
                        .update(cx, |card, cx| card.replace(proposal.clone(), cx));
                }
                None => {
                    let card = cx.new(|_| ProposalCard::new(proposal.clone()));
                    let events = cx.subscribe(&card, move |notes, card, event, cx| {
                        let proposal = card.read(cx).proposal.clone();
                        notes.decide(proposal, event, cx);
                    });
                    let proposed = Proposed {
                        card,
                        tried: None,
                        answers: None,
                        _events: events,
                    };
                    self.proposed.insert(id, proposed);
                }
            }
        }
        self.try_proposals(cx);
    }

    /// Shows on each card what it finds. A comment can be read later than what was proposed for it.
    fn try_proposals(&mut self, cx: &mut Context<Self>) {
        let mut untried = Vec::new();
        for (id, proposed) in &mut self.proposed {
            let proposal = &proposed.card.read(cx).proposal;
            let comment = self.comments.read(cx).find(*id);
            if let Some(comment) = comment
                && proposed.tried.as_ref() != Some(proposal)
            {
                proposed.tried = Some(proposal.clone());
                untried.push((proposal.clone(), comment.clone()));
            }
        }
        for (proposal, comment) in untried {
            self.try_proposal(proposal, comment, cx);
        }
    }

    fn try_proposal(&self, proposal: Proposal, comment: Comment, cx: &mut Context<Self>) {
        let looking = self.saved.run(move |saved| saved.look_at(&comment));
        let (root, version) = (self.root.clone(), self.version.clone());
        let most = self.settings.most_found;
        cx.spawn(async move |notes, cx| {
            let looked = looking.await;
            let pattern = proposal.pattern.clone();
            let trying = run_in_background(cx, move || {
                let commented = looked?.commented;
                let tried = try_pattern(&pattern, &root, &version, commented.as_ref(), most);
                tried.map_err(|error| error.text())
            });
            let tried = trying.await.map_err(SharedString::from);
            let _ = notes.update(cx, |notes, cx| {
                let Some(shown) = notes.proposed.get(&proposal.comment) else {
                    return;
                };
                shown.card.update(cx, |card, cx| {
                    // There can be a better one by now.
                    if card.proposal == proposal {
                        card.show_result(tried, cx);
                    }
                });
            });
        })
        .detach();
    }

    fn follow_comments(&mut self, cx: &mut Context<Self>) {
        self.requests = self.comments.read(cx).requests();
        self.try_proposals(cx);
        let requests = self.requests.values();
        let answered = requests.filter(|request| request.handled_at.is_some());
        let answered = answered.map(|request| request.id);
        let new: Vec<i64> = answered
            .filter(|id| !self.known_answers.contains(id))
            .collect();
        if !new.is_empty() {
            self.read_proposals_of(new, cx);
        }
        self.show_requests(cx);
    }

    /// An agent proposes first and then says that it is done, but the window can read that the other way round.
    fn read_proposals_of(&self, answered: Vec<i64>, cx: &mut Context<Self>) {
        let reading = self.saved.run(SavedNotes::read_changed);
        cx.spawn(async move |notes, cx| {
            let read = reading.await;
            let _ = notes.update(cx, |notes, cx| {
                notes.known_answers.extend(answered);
                match read {
                    Ok(Some(found)) => notes.show_found(found, cx),
                    Ok(None) => notes.show_requests(cx),
                    Err(problem) => notes.tell(problem, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Tells the cards what their agent does. A request is of no use to the user once its answer is on a card.
    fn show_requests(&self, cx: &mut Context<Self>) {
        let session = self.comments.read(cx).session();
        for (id, proposed) in &self.proposed {
            let request = self.requests.get(id);
            let is_new =
                |request: &&Comment| is_for_better(request) && proposed.answers != Some(request.id);
            let is_known = |request: &&Comment| self.known_answers.contains(&request.id);
            let asked = if self.is_sending(*id, cx) {
                Asked::Sending
            } else {
                match request.filter(is_new) {
                    Some(request) if request.handled_at.is_none() => {
                        Asked::Waiting(Box::new(request.clone()), session)
                    }
                    _ => Asked::Nothing,
                }
            };
            let answered = request.filter(is_known);
            // Without a new proposal, the user has to know why.
            let answer = answered.filter(|request| is_new(request) || request.needs_user);
            let answer = answer.map(|request| request.answer.clone().unwrap_or_default());
            proposed
                .card
                .update(cx, |card, cx| card.show_asked(asked, answer, cx));
            if answered.is_some() {
                self.comments
                    .update(cx, |comments, cx| comments.take_back(*id, cx));
            }
        }
    }

    /// Without another "Remember this" for a comment that something is open for.
    fn show_remembering(&mut self, cx: &mut Context<Self>) {
        let remembered = self.found.iter().flat_map(|found| &found.remembered);
        let done = remembered.map(|id| (*id, Remembering::Done));
        let changing = self.changing.iter().filter_map(|work| match work {
            Work::Comment(id) => Some(*id),
            Work::Note(_) | Work::Match(_) => None,
        });
        let open = self.open.iter().filter_map(|open| match open.about {
            FormAbout::Comment(id) => Some(id),
            FormAbout::Note(..) => None,
        });
        let busy = self
            .asked(cx)
            .into_iter()
            .chain(self.proposed.keys().copied())
            .chain(self.same.map(|same| same.comment))
            .chain(changing)
            .chain(open)
            .map(|id| (id, Remembering::Busy));
        let remembering = done.chain(busy).collect();
        self.comments.update(cx, |comments, cx| {
            comments.show_remembering(remembering, cx)
        });
    }

    fn decide(&mut self, proposal: Proposal, event: &ProposalEvent, cx: &mut Context<Self>) {
        let id = proposal.comment;
        match event {
            ProposalEvent::Accepted { is_for_all } => {
                let is_for_all = *is_for_all;
                let accept = move |store: &mut NoteStore, repository: &str| {
                    let note = NewNote {
                        text: proposal.text,
                        pattern: proposal.pattern,
                        repository: (!is_for_all).then(|| repository.to_owned()),
                    };
                    store.add(&note, id, repository).map(|_| ())
                };
                self.change(
                    Work::Comment(id),
                    accept,
                    move |notes, saved, cx| {
                        if saved.is_ok() {
                            notes.take_back_request(id, cx);
                        }
                        notes.tell_not_saved(saved, cx);
                    },
                    cx,
                );
            }
            ProposalEvent::Declined => self.drop_proposal(id, cx),
            ProposalEvent::BetterAsked(feedback) => {
                self.take_back_request(id, cx);
                let better = format!("{} {feedback}", t!("notes.request_better"));
                if let Some(request) = self.describe_request(id, &better, cx) {
                    self.comments
                        .update(cx, |comments, cx| comments.send(request, Some(id), cx));
                }
            }
            ProposalEvent::EditAsked => cx.emit(NotesEvent::EditAsked(id)),
            ProposalEvent::FeedbackClosed => cx.emit(NotesEvent::FormClosed),
        }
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

    /// Nothing happens while the same is still being saved.
    fn change(
        &mut self,
        work: Work,
        change: impl FnOnce(&mut NoteStore, &str) -> Result<(), DatabaseError> + Send + 'static,
        finish: impl FnOnce(&mut Self, Result<(), String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.changing.insert(work.clone()) {
            return;
        }
        cx.notify();
        let changing = self.saved.run(move |saved| saved.change(change));
        cx.spawn(async move |notes, cx| {
            let changed = changing.await;
            let _ = notes.update(cx, |notes, cx| {
                notes.changing.remove(&work);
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

    /// Asks an agent for a note, so the user only has to accept it.
    fn remember(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.proposed.contains_key(&id) || self.is_open_for(id) || self.is_waiting(id, cx) {
            return;
        }
        self.look_at(id, window, cx, move |notes, _, looked, _, cx| {
            if let Some(note) = looked.same {
                notes.same = Some(SameNote { comment: id, note });
                cx.notify();
            } else {
                notes.ask_agent(id, cx);
            }
        });
    }

    /// With what an agent proposed, when it did.
    pub fn edit_by_hand(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.look_at(id, window, cx, Self::start_by_hand);
    }

    fn look_at(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
        go_on: impl FnOnce(&mut Self, &Comment, LookedAt, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(comment) = self.comments.read(cx).find(id).cloned() else {
            return;
        };
        let work = Work::Comment(id);
        if !self.changing.insert(work.clone()) {
            return;
        }
        let looked_at = comment.clone();
        let looking = self.saved.run(move |saved| saved.look_at(&looked_at));
        cx.spawn_in(window, async move |notes, cx| {
            let looked = looking.await;
            let _ = notes.update_in(cx, |notes, window, cx| {
                notes.changing.remove(&work);
                match looked {
                    Ok(looked) => go_on(notes, &comment, looked, window, cx),
                    Err(problem) => notes.tell_not_saved(Err(problem), cx),
                }
            });
        })
        .detach();
    }

    fn is_sending(&self, comment: i64, cx: &App) -> bool {
        let mut sending = self.comments.read(cx).sending_about();
        sending.any(|about| about == comment)
    }

    /// Whether an agent still has to do something for it.
    fn is_waiting(&self, comment: i64, cx: &App) -> bool {
        let request = self.requests.get(&comment);
        request.is_some_and(|request| request.handled_at.is_none()) || self.is_sending(comment, cx)
    }

    fn ask_agent(&mut self, comment: i64, cx: &mut Context<Self>) {
        self.same = None;
        // The user can have declined it earlier.
        let allow = move |store: &mut NoteStore, _: &str| store.allow_proposal(comment);
        self.change(
            Work::Comment(comment),
            allow,
            move |notes, saved, cx| {
                if saved.is_ok()
                    && !notes.is_waiting(comment, cx)
                    && let Some(request) = notes.describe_request(comment, "", cx)
                {
                    // An earlier answer without a proposal.
                    notes.take_back_request(comment, cx);
                    notes
                        .comments
                        .update(cx, |comments, cx| comments.send(request, Some(comment), cx));
                }
                notes.tell_not_saved(saved, cx);
            },
            cx,
        );
    }

    /// With the comment itself. An agent can't read one that is handled or not sent yet, as on someone else's pull
    /// request.
    fn describe_request(&self, id: i64, wish: &str, cx: &App) -> Option<String> {
        let comment = self.comments.read(cx).find(id)?;
        let path = comment.about.path()?;
        let place = match comment.about.lines() {
            Some(lines) => format!("{}: {}", lines.text_with(path), lines.code.trim()),
            None => path.to_owned(),
        };
        let request = t!("notes.request", id = id);
        let details = t!("notes.request_details", place = place, text = comment.text);
        let parts = [&*request, wish, &*details].into_iter();
        let parts: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
        Some(parts.join(" "))
    }

    fn count_with_same(&mut self, cx: &mut Context<Self>) {
        if let Some(SameNote { comment, note }) = self.same.take() {
            let count = move |store: &mut NoteStore, repository: &str| {
                store.ask_again(note, comment, repository)
            };
            self.change(Work::Comment(comment), count, Self::tell_not_saved, cx);
        }
    }

    fn start_by_hand(
        &mut self,
        comment: &Comment,
        looked: LookedAt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.same = None;
        let id = comment.id;
        let proposal = self.proposal_for(id).cloned();
        let hint = if proposal.is_some() {
            t!("notes.proposed")
        } else {
            t!("notes.write_yourself")
        };
        let (text, pattern) = proposal.map_or_else(
            || {
                let pattern = WrittenPattern {
                    code: String::new(),
                    files: files_like(comment.about.path().unwrap_or_default()),
                };
                (comment.text.clone(), pattern)
            },
            |proposal| (proposal.text, proposal.pattern),
        );
        let note = NewNote {
            text,
            pattern,
            repository: Some(looked.repository),
        };
        let tried_on = TriedOn {
            root: self.root.clone(),
            version: self.version.clone(),
            commented: looked.commented,
            most_found: self.settings.most_found,
        };
        let about = FormAbout::Comment(id);
        self.open_form(about, note, hint.to_string(), tried_on, window, cx);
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
        let open = self.open.as_ref();
        if open.is_some_and(|open| open.form.read(cx).is_changed(cx)) {
            cx.emit(NotesEvent::Told(t!("notes.finish_first").to_string()));
            return;
        }
        let form = cx.new(|cx| {
            let mut form = NoteForm::new(note, FirstField::Pattern, window, cx);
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
                let work = match about {
                    FormAbout::Comment(comment) => Work::Comment(comment),
                    FormAbout::Note(id, _) => Work::Note(id),
                };
                let save = move |store: &mut NoteStore, repository: &str| match about {
                    FormAbout::Comment(comment) => {
                        store.add(&note, comment, repository).map(|_| ())
                    }
                    FormAbout::Note(id, _) => store.edit(id, &note),
                };
                self.change(work, save, Self::close_saved_form, cx);
            }
            (FormEvent::Closed, _) => self.close_form(cx),
        }
    }

    fn drop_proposal(&mut self, comment: i64, cx: &mut Context<Self>) {
        self.take_back_request(comment, cx);
        let decline = move |store: &mut NoteStore, _: &str| store.decline(comment);
        self.change(Work::Comment(comment), decline, Self::tell_not_saved, cx);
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
        self.comments
            .update(cx, |comments, cx| comments.take_back(comment, cx));
    }

    fn say_fine(&mut self, found: NoteMatch, cx: &mut Context<Self>) {
        let (note, place) = (found.note, position_of(&found));
        let work = Work::Match(key_of(&found));
        let say = move |store: &mut NoteStore, repository: &str| store.say_fine(repository, &found);
        let most = self.settings.fine_before_asking;
        self.change(
            work,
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
        let work = Work::Match(key_of(&found));
        if !self.changing.insert(work.clone()) {
            return;
        }
        let place = CommentPlace {
            path: found.path,
            side: Side::New,
            line: found.line,
            lines_above: 0,
            code: found.code,
        };
        let (notes, note) = (cx.weak_entity(), found.note);
        let count = move |comment: Option<i64>, cx: &mut App| {
            // The comment is sent, also when the review is closed by now.
            let _ = notes.update(cx, |notes, cx| {
                notes.changing.remove(&work);
                let Some(comment) = comment else {
                    return;
                };
                let count = move |store: &mut NoteStore, repository: &str| {
                    store.ask_again(note, comment, repository)
                };
                notes.change(work, count, Self::tell_not_saved, cx);
            });
        };
        self.comments.update(cx, |comments, cx| {
            comments.send_on_line(place, text, count, cx)
        });
    }

    fn keep_doubted(&mut self, cx: &mut Context<Self>) {
        if let Some(doubted) = self.doubted.take() {
            let keep = move |store: &mut NoteStore, _: &str| store.keep(doubted.note);
            self.change(Work::Note(doubted.note), keep, Self::tell_not_saved, cx);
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
                self.change(Work::Note(note), delete, Self::tell_not_saved, cx);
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

    /// Of one note, on the start page.
    fn toggle_listed(&mut self, note: i64, cx: &mut Context<Self>) {
        if !self.listed.remove(&note) {
            self.listed.insert(note);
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
