//! A review of which everything is read. It keeps up with the edits in the worktree.

use std::collections::{HashMap, HashSet};
use std::iter;
use std::ops::Range;
use std::time::Duration;

use async_channel::Receiver;
use gpui_kit::component::diff::{DiffEvent, DiffFile, DiffLinePosition, DiffState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Pixels, SharedString,
    Subscription, Task, Window,
};
use offleash_core::arrangement::Arrangements;
use offleash_core::changes::{Edit, FileChange};
use offleash_core::commented::CommentedStore;
use offleash_core::comments::{AnswerOrder, CommentStore, PagePlace};
use offleash_core::database::DatabaseError;
use offleash_core::discussions::Discussions;
use offleash_core::inbox::Worktree;
use offleash_core::look::{Latest, LatestLook, LookError, ReadChanges, ReadReview, Source};
use offleash_core::reviewed::{EarlierMarks, ReviewState, ReviewedStore, save_progress};
use offleash_core::settings::{FileListSettings, SettingsError, SettingsFile};
use offleash_core::summary::Summaries;
use offleash_core::version::Version;
use offleash_core::watch::{EditedPaths, WatchEvent, WorktreeWatch};
use rust_i18n::t;

use crate::background::{BackgroundStore, TIME_UNTIL_RETRY, run_in_background};
use crate::comments::{Comments, CommentsSent, PlaceChosen, SavedIn, ShownCode, follow_line};
use crate::desktop_programs::{DesktopPrograms, Started};
use crate::error_text::ErrorText as _;
use crate::history::History;
use crate::inbox::worktree_name;
use crate::jump::Step;
use crate::jump::jump_to_line;
use crate::notes::{NotesEvent, ReviewNotes};
use crate::other_programs::{OtherPrograms, OtherProgramsEvent};
use crate::peek::Peek;
use crate::pull_requests::PullRequestInReview;
use crate::rendering::{Enlarged, RenderedFiles, Tried};
use crate::review::ShownPlace;
use crate::review::arranging::FromAgent;
use crate::review::conversation::{PullRequestPage, PullRequestPageEvent};
use crate::review::enlarging::LargePicture;
use crate::review::live::{LiveChanges, ReviewError, diff_mode, in_order, new_diff};
use crate::review::navigation::{MadeRoom, Spot};
use crate::review::previews::Previews;
use crate::review::searching::Search;
use crate::review::stepping::CurrentChange;
use crate::side_panel::{ListedReview, PanelEvent, SidePanel};
use crate::web_pages::{AgentShows, NotOpened, WebPages};

/// What a review keeps for when it is together with others.
pub(super) struct WithOthers {
    own_side_panel: Entity<SidePanel>,
    /// Null while it is on its own.
    following: Option<Subscription>,
    /// The review this one was opened from, and how far back that is.
    pub(super) came_from: Option<(Entity<ListedReview>, usize)>,
    /// Applied at the next draw, when the reader stepped here from another review.
    pub(super) wants_stop: Option<Step>,
}

impl WithOthers {
    fn none(own_side_panel: Entity<SidePanel>) -> Self {
        Self {
            own_side_panel,
            following: None,
            came_from: None,
            wants_stop: None,
        }
    }
}

pub struct LoadedReview {
    pub(super) live: LiveChanges,
    /// Its own, or the one it shares with the reviews that are together with it.
    pub(super) side_panel: Entity<SidePanel>,
    pub(super) others: WithOthers,
    pub(super) comments: Entity<Comments>,
    reviewed: BackgroundStore<ReviewedStore>,
    pub(super) commented: BackgroundStore<CommentedStore>,
    settings: BackgroundStore<SettingsFile>,
    /// The branch that is built right on top of this one.
    pub(super) next_in_stack: Option<String>,
    pub(super) peek: Option<Peek>,
    /// The name under the pointer, when a click on it leads somewhere.
    pub(super) link: Option<(DiffLinePosition, Range<usize>)>,
    /// The line under the pointer, with every name in it that leads somewhere.
    pub(super) hovered_links: Option<(DiffLinePosition, Vec<Range<usize>>)>,
    pub(super) current_change: Option<CurrentChange>,
    pub(super) search: Option<Search>,
    pub(super) previews: Previews,
    pub(super) rendered: Entity<RenderedFiles>,
    pub(super) desktop_programs: Entity<DesktopPrograms>,
    pub(super) pages: Entity<WebPages>,
    pub(super) notes: Entity<ReviewNotes>,
    pub(super) pull_request_page: Entity<PullRequestPage>,
    /// The picture that covers the page.
    pub(super) large: Option<LargePicture>,
    /// Jumps to every new edit, until the reader takes over.
    pub(super) is_following: bool,
    pub(super) notice: Option<SharedString>,
    /// Why the review is not what the worktree is now. Null again after the next edit that can be shown.
    pub(super) not_refreshed: Option<SharedString>,
    /// The worktree was deleted.
    pub(super) is_gone: bool,
    is_on_screen: bool,
    /// What the worktree is now, while a comment on what it was is being written.
    moved_to: Option<Worktree>,
    pub(super) history: History<Spot>,
    /// Null until the reader decides. Until then the width of the window does.
    pub(super) shows_files: Option<bool>,
    /// Of the whole review, also the bar above the changes.
    pub(super) focus: FocusHandle,
    /// So Page Down works right after opening a group.
    pub(super) wants_focus_on_code: bool,
    /// The comment to write a note for. Its form needs the window.
    pub(super) wants_note_form: Option<i64>,
    pub(super) wants_focus_on_draft: bool,
    /// Its tab needs the window.
    pub(super) wants_comment_list: bool,
    /// What a chosen comment is about.
    pub(super) wants_web_page: Option<PagePlace>,
    /// What was known about the files the reader marked as reviewed last, to undo it.
    pub(super) finished: Option<EarlierMarks>,
    /// A comment to go to as soon as it is read.
    pub(super) wants_comment: Option<i64>,
    /// The last one the reader went to, also when it is closed by now.
    pub(super) seen_answer: Option<AnswerOrder>,
    had_draft: bool,
    pub(super) regrouping: Option<Task<()>>,
    /// Something changed while the groups were being worked out.
    pub(super) is_regrouping_late: bool,
    /// Reads what opens next, such as code or the commits of a line.
    pub(super) opening: Option<Task<()>>,
    pub(super) refreshing_peek: Option<Task<()>>,
    pub(super) made_room: Option<MadeRoom>,
    /// How much of the window is below the last click, to see whether something fits there.
    pub(super) room_below_click: Pixels,
    _updates: Vec<Task<()>>,
}

/// What the loaded review can't do itself, because it is about another one.
pub enum LoadedEvent {
    /// Another branch is checked out, or the base is gone. This is what the worktree is now.
    Moved(Worktree),
    /// Without a name it is the code in the worktree itself.
    BranchChosen(Option<String>, Option<ShownPlace>),
    NextReviewWanted,
    /// The user chose something of this review in the list beside another one.
    ScreenWanted,
    /// Whether the user was reading in Offleash.
    AgentShowsPages {
        is_reading: bool,
    },
}

impl EventEmitter<LoadedEvent> for LoadedReview {}

impl LoadedReview {
    pub fn new(
        read: ReadReview,
        files: HashMap<String, DiffFile>,
        events: Receiver<WatchEvent>,
        focus: FocusHandle,
        pull_request: Entity<PullRequestInReview>,
        cx: &mut Context<Self>,
    ) -> Self {
        let ReadReview {
            changes: read,
            comments,
            discussions,
            arrangements,
            summaries,
            reviewed,
            commented,
            watch,
        } = read;
        let source = &read.source;
        let refresh_time = Duration::from_millis(read.settings.refresh_milliseconds);
        let shown = in_order(&read.changes, &files);
        let saved_in = find_comments(&read, comments, discussions);
        let settings = SettingsFile::in_folder(&source.data_folder);
        let comments = Self::connect_comments(saved_in, shown.clone(), refresh_time, cx);
        let diff = cx.new(|cx| new_diff(shown, &read.settings, cx));
        Self::listen_to(&diff, cx);
        let (listed, side_panel) = Self::list_review(source, read.settings.file_list, cx);

        // A branch in git stays as it is.
        let (notice, updates) = watch.map_or_else(Default::default, |watch| {
            let from_agent = find_work_of_agent(&read, arrangements, summaries);
            let agent = Self::follow_agent(from_agent, refresh_time, cx);
            let (notice, edits) = Self::follow_worktree(source.clone(), watch, events, cx);
            (notice, iter::once(agent).chain(edits).collect())
        });

        let mut live = LiveChanges::new(read, files, diff, listed);
        live.show_first(cx);
        Self::clean_up_at_the_end(cx);
        let (programs, rendered, desktop_programs) = Self::connect_programs(&live, cx);
        let pages = Self::connect_pages(&live, programs, comments.clone(), cx);
        let notes = Self::connect_notes(&live, comments.clone(), cx);
        let page = PullRequestPage::new(&live, &side_panel, &comments, pull_request, cx);
        Self::connect_pull_request(&page, cx);
        Self {
            live,
            others: WithOthers::none(side_panel.clone()),
            side_panel,
            comments,
            reviewed: BackgroundStore::new(reviewed, cx),
            commented: BackgroundStore::new(commented, cx),
            settings: BackgroundStore::new(settings, cx),
            next_in_stack: None,
            peek: None,
            link: None,
            hovered_links: None,
            current_change: None,
            search: None,
            previews: Previews::default(),
            rendered,
            desktop_programs,
            pages,
            notes,
            pull_request_page: page,
            large: None,
            is_following: false,
            notice,
            not_refreshed: None,
            is_gone: false,
            is_on_screen: false,
            moved_to: None,
            history: History::default(),
            shows_files: None,
            focus,
            wants_focus_on_code: false,
            wants_note_form: None,
            wants_focus_on_draft: false,
            wants_comment_list: false,
            wants_web_page: None,
            finished: None,
            wants_comment: None,
            seen_answer: None,
            had_draft: false,
            regrouping: None,
            is_regrouping_late: false,
            opening: None,
            refreshing_peek: None,
            made_room: None,
            room_below_click: Pixels::ZERO,
            _updates: updates,
        }
    }

    /// Pictures stay in memory until they are let go of.
    fn clean_up_at_the_end(cx: &mut Context<Self>) {
        cx.on_release(|review, cx| review.previews.forget_all(cx))
            .detach();
    }

    fn connect_programs(
        live: &LiveChanges,
        cx: &mut Context<Self>,
    ) -> (
        Entity<OtherPrograms>,
        Entity<RenderedFiles>,
        Entity<DesktopPrograms>,
    ) {
        let settings = live.settings.rendering.clone();
        let (data_folder, root) = (&live.source.data_folder, live.source.root.clone());
        let programs = cx.new(|cx| OtherPrograms::new(data_folder, root, settings, cx));
        cx.subscribe(&programs, |review, _, event, cx| {
            if let OtherProgramsEvent::NotRemembered(reason) = event {
                let text = t!("review.not_remembered", reason = reason).to_string();
                review.notify_about(text, cx);
            }
        })
        .detach();

        let source = live.source.clone();
        let rendered = cx.new(|cx| RenderedFiles::new(source, programs.clone(), cx));
        cx.observe(&rendered, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&rendered, |review, _, Enlarged(path), cx| {
            review.enlarge(LargePicture::Rendering(path.clone()), cx);
        })
        .detach();
        cx.subscribe(&rendered, |review, _, Tried(view), cx| {
            review.try_file(view, cx)
        })
        .detach();
        let desktop_programs = Self::connect_desktop_programs(live, programs.clone(), cx);
        (programs, rendered, desktop_programs)
    }

    fn connect_desktop_programs(
        live: &LiveChanges,
        programs: Entity<OtherPrograms>,
        cx: &mut Context<Self>,
    ) -> Entity<DesktopPrograms> {
        let source = live.source.clone();
        let found = cx.new(|cx| DesktopPrograms::new(source, programs, cx));
        cx.observe(&found, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&found, |review, _, Started(view), cx| {
            review.try_file(view, cx);
        })
        .detach();
        found
    }

    fn connect_pages(
        live: &LiveChanges,
        programs: Entity<OtherPrograms>,
        comments: Entity<Comments>,
        cx: &mut Context<Self>,
    ) -> Entity<WebPages> {
        let (source, changes) = (live.source.clone(), &live.changes);
        let comment = move |place, window: &mut Window, cx: &mut App| {
            comments.update(cx, |comments, cx| comments.start_on_page(place, window, cx));
        };
        let pages = cx.new(|cx| WebPages::new(source, changes, programs, comment, cx));
        cx.observe(&pages, |review: &mut Self, pages, cx| {
            let has_pages = pages.read(cx).is_useful(cx);
            let listed = &review.live.listed;
            listed.update(cx, |listed, cx| listed.show_pages(has_pages, cx));
            cx.notify();
        })
        .detach();
        cx.subscribe(&pages, |review, _, NotOpened(reason), cx| {
            review.notify_about(reason.clone(), cx);
        })
        .detach();
        cx.subscribe(&pages, |review, _, shows: &AgentShows, cx| {
            let is_reading = shows.is_reading;
            // Another page would take the keys away.
            if !(is_reading && review.comments.read(cx).is_writing(cx)) {
                review.show_web_pages(cx);
            }
            cx.emit(LoadedEvent::AgentShowsPages { is_reading });
        })
        .detach();
        pages
    }

    fn connect_pull_request(page: &Entity<PullRequestPage>, cx: &mut Context<Self>) {
        cx.observe(page, |_, _, cx| cx.notify()).detach();
        cx.subscribe(page, |review, _, event, cx| match event {
            PullRequestPageEvent::CodeChosen(link) => review.show_code_of_discussion(link, cx),
            PullRequestPageEvent::ReviewWanted => review.continue_reviewing(cx),
        })
        .detach();
    }

    fn connect_notes(
        live: &LiveChanges,
        comments: Entity<Comments>,
        cx: &mut Context<Self>,
    ) -> Entity<ReviewNotes> {
        let (settings, changes) = (&live.settings, live.changes.files());
        let refresh_time = Duration::from_millis(settings.refresh_milliseconds);
        let settings = settings.notes.clone();
        let source = &live.source;
        let notes =
            cx.new(|cx| ReviewNotes::new(source, changes, settings, refresh_time, comments, cx));
        cx.observe(&notes, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&notes, |review, _, event, cx| match event {
            NotesEvent::EditAsked(id) => {
                review.wants_note_form = Some(*id);
                review.show_comment(*id, cx);
            }
            NotesEvent::LineChosen(line) => review.show_line(line.clone(), cx),
            NotesEvent::CommentChosen(id) => review.show_comment(*id, cx),
            NotesEvent::FormClosed => {
                review.wants_focus_on_code = true;
                cx.notify();
            }
            NotesEvent::Told(text) => review.notify_about(text.clone(), cx),
        })
        .detach();
        notes
    }

    fn connect_comments(
        saved_in: SavedIn,
        files: Vec<DiffFile>,
        refresh_time: Duration,
        cx: &mut Context<Self>,
    ) -> Entity<Comments> {
        let comments = cx.new(|cx| Comments::new(saved_in, files, refresh_time, cx));
        cx.observe(&comments, |review: &mut Self, comments, cx| {
            let shown = comments.read(cx);
            let (history, session) = (shown.history(), shown.session());
            let is_someone_elses = shown.pull_request().is_some();
            let request = shown.request_for_agent();
            review.live.listed.update(cx, |listed, cx| {
                listed.show_comments(history, session, request, is_someone_elses, cx);
            });
            review.start_at_pull_request(cx);
            let has_draft = comments.read(cx).draft_about().is_some();
            review.close_request_for_summary(cx);
            // The keys do nothing while the closed text field has the focus.
            review.wants_focus_on_code |= review.had_draft && !has_draft;
            review.had_draft = has_draft;
            review.go_to_wanted_comment(cx);
            if let Some(worktree) = review.moved_to.take() {
                review.move_along(worktree, cx);
            }
            cx.notify();
        })
        .detach();
        cx.subscribe(&comments, |review, _, _: &CommentsSent, cx| {
            review.remember_commented(cx)
        })
        .detach();
        cx.subscribe(&comments, |review, _, chosen: &PlaceChosen, cx| {
            review.show_line(chosen.0.clone(), cx);
        })
        .detach();
        comments
    }

    fn list_review(
        source: &Source,
        file_list: FileListSettings,
        cx: &mut Context<Self>,
    ) -> (Entity<ListedReview>, Entity<SidePanel>) {
        let (root, version) = (source.root.clone(), source.version.clone());
        let branch = source.branch.clone();
        let listed = cx.new(|_| ListedReview::new(root, version, branch));
        cx.subscribe(&listed, |review, _, event, cx| {
            review.answer_list(event, cx);
            if !event.goes_somewhere() || review.is_on_screen {
                return;
            }
            if !matches!(event, PanelEvent::ReturnWanted) {
                let from = review.side_panel.read(cx).on_screen(cx);
                review.others.came_from = from.map(|from| (from, review.history.steps_back()));
            }
            cx.emit(LoadedEvent::ScreenWanted);
        })
        .detach();
        SidePanel::set_file_list(file_list, cx);
        (listed.clone(), SidePanel::open(listed, cx))
    }

    pub(super) fn shared_list(&self) -> Option<&Entity<SidePanel>> {
        self.others.following.is_some().then_some(&self.side_panel)
    }

    pub(super) fn share_list(&mut self, shared: Option<Entity<SidePanel>>, cx: &mut Context<Self>) {
        // The top bar and the overview tell about the others too.
        let following = shared
            .as_ref()
            .map(|shared| cx.observe(shared, |_, _, cx| cx.notify()));
        self.others.following = following;
        self.side_panel = shared.unwrap_or_else(|| self.others.own_side_panel.clone());
        self.others.came_from = None;
        cx.notify();
    }

    /// The review the reader was in before the first step in this one. Null when that is not the last step.
    pub(super) fn review_before(&self) -> Option<&Entity<ListedReview>> {
        let (review, steps) = self.others.came_from.as_ref()?;
        (*steps == self.history.steps_back()).then_some(review)
    }

    fn answer_list(&mut self, event: &PanelEvent, cx: &mut Context<Self>) {
        match event {
            PanelEvent::ChangeChosen(path) => self.show_change(path, cx),
            PanelEvent::FileChosen(path) => self.open_file(path, cx),
            PanelEvent::ReviewToggled(path) => self.toggle_reviewed(path, cx),
            PanelEvent::CommentChosen(id) => self.show_comment(*id, cx),
            PanelEvent::CommentChanged(id, change) => {
                self.comments
                    .update(cx, |comments, cx| comments.change(*id, *change, cx));
            }
            PanelEvent::PullRequestChosen => self.show_pull_request(cx),
            PanelEvent::OverviewChosen => self.show_overview(cx),
            PanelEvent::PagesChosen => self.show_web_pages(cx),
            PanelEvent::GroupChosen(number) => self.show_group(*number, cx),
            PanelEvent::GroupFileChosen(path) => self.show_file_in_group(path, cx),
            PanelEvent::GroupReviewToggled(number, click) => {
                self.toggle_group_reviewed(*number, Some(*click), cx);
            }
            PanelEvent::GroupSteppedTo(number, step) => {
                self.show_group(*number, cx);
                self.others.wants_stop = Some(*step);
            }
            PanelEvent::UndoWanted { shows_files } => self.undo_own_finish(*shows_files, cx),
            PanelEvent::SendWanted => self.comments.update(cx, |all, cx| all.send_held(cx)),
            PanelEvent::ReturnWanted => {}
            PanelEvent::ListChanged(list) => {
                let list = *list;
                self.remember(move |settings| settings.set_file_list(list), cx);
            }
        }
    }

    pub(super) fn comments(&self) -> &Entity<Comments> {
        &self.comments
    }

    /// Only the code in a worktree changes while someone looks at it.
    pub(super) fn is_live(&self) -> bool {
        self.live.source.version == Version::Worktree
    }

    pub(super) fn set_on_screen(&mut self, is_on_screen: bool, cx: &mut Context<Self>) {
        self.is_on_screen = is_on_screen;
        self.live
            .listed
            .update(cx, |listed, cx| listed.set_on_screen(is_on_screen, cx));
        // So the keys work right away.
        let is_writing = self.comments.read(cx).is_writing(cx);
        self.wants_focus_on_code = is_on_screen && !is_writing;
        self.wants_focus_on_draft = is_on_screen && is_writing;
        self.remember_progress();
        cx.notify();
    }

    /// Changes nobody looked at don't count as seen.
    fn remember_progress(&self) {
        if self.is_on_screen {
            self.save_progress();
        }
    }

    fn save_progress(&self) {
        let live = &self.live;
        let (progress, worktree) = (live.progress(), live.worktree.clone());
        let (branch, data_folder) = (live.source.branch.clone(), live.source.data_folder.clone());
        let saving = self.reviewed.run(move |_| {
            // The inbox shows it. It is no reason to disturb a review.
            let _ = save_progress(&data_folder, &worktree, branch.as_deref(), progress);
        });
        drop(saving);
    }

    pub(super) fn listen_to(diff: &Entity<DiffState>, cx: &mut Context<Self>) {
        cx.subscribe(diff, |review, _, event, cx| match event {
            DiffEvent::Scrolled => {
                review.pause_following(cx);
                review.tell_file_at_top(cx);
            }
            DiffEvent::SelectionEnded(lines) => review.toggle_origin(lines, cx),
            _ => {}
        })
        .detach();
    }

    /// Gives a notice when edits don't show by themselves.
    fn follow_worktree(
        source: Source,
        watch: Result<WorktreeWatch, String>,
        events: Receiver<WatchEvent>,
        cx: &mut Context<Self>,
    ) -> (Option<SharedString>, Option<Task<()>>) {
        match watch {
            Ok(watch) => (None, Some(Self::follow_edits(source, watch, events, cx))),
            Err(reason) => {
                let notice = t!("review.not_watched", reason = reason).to_string();
                (Some(notice.into()), None)
            }
        }
    }

    /// Reads what every edit changed, for as long as the review is open.
    fn follow_edits(
        source: Source,
        watch: WorktreeWatch,
        events: Receiver<WatchEvent>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |review, cx| {
            // Watching stops when this is dropped.
            let _watch = watch;
            let mut unread: Option<EditedPaths> = None;
            loop {
                let first = if unread.is_some() {
                    cx.background_executor().timer(TIME_UNTIL_RETRY).await;
                    None
                } else {
                    let Ok(event) = events.recv().await else {
                        return;
                    };
                    Some(event)
                };
                // Reading can take longer than an agent needs for the next edits. They are all read at once.
                let waiting = iter::from_fn(|| events.try_recv().ok());
                for event in first.into_iter().chain(waiting) {
                    let WatchEvent::Edited(paths) = event else {
                        let _ = review.update(cx, |review, cx| {
                            review.is_gone = true;
                            review.not_refreshed = Some(t!("review.gone").to_string().into());
                            cx.notify();
                        });
                        return;
                    };
                    unread = Some(match unread.take() {
                        Some(earlier) => earlier.and(paths),
                        None => paths,
                    });
                }
                let Some(paths) = unread.take() else {
                    continue;
                };
                let (source, looked_at) = (source.clone(), paths.clone());
                let latest = run_in_background(cx, move || source.look_again(&looked_at)).await;
                let is_read = review.update(cx, |review, cx| review.show_latest(latest, cx));
                match is_read {
                    Ok(true) => {}
                    // What is on screen stays, and these files are read again.
                    Ok(false) => unread = Some(paths),
                    Err(_) => return,
                }
            }
        })
    }

    /// False when it could not be shown.
    fn show_latest(&mut self, latest: Result<Latest, LookError>, cx: &mut Context<Self>) -> bool {
        let shown = match latest {
            Ok(Latest::Look(look)) => self.take_over(look, cx),
            Ok(Latest::Moved(worktree)) => {
                self.move_along(worktree, cx);
                return true;
            }
            Err(error) => Err(error.into()),
        };
        if let Err(error) = &shown {
            self.not_refreshed = Some(error.text().into());
            cx.notify();
        }
        shown.is_ok()
    }

    /// Shows what the worktree is now, but never with a comment that isn't saved.
    fn move_along(&mut self, worktree: Worktree, cx: &mut Context<Self>) {
        if self.comments.read(cx).is_writing(cx) {
            let name = worktree_name(&worktree);
            let text = t!("review.moved", name = name, base = worktree.base);
            self.not_refreshed = Some(text.to_string().into());
            self.moved_to = Some(worktree);
            cx.notify();
        } else {
            cx.emit(LoadedEvent::Moved(worktree));
        }
    }

    fn take_over(&mut self, latest: LatestLook, cx: &mut Context<Self>) -> Result<(), ReviewError> {
        let edits = self.live.take_over(latest)?;
        self.not_refreshed = None;
        self.moved_to = None;
        self.pages
            .update(cx, |pages, cx| pages.follow_code(&self.live.changes, cx));
        let changes = self.live.changes.files();
        self.notes
            .update(cx, |notes, cx| notes.follow_code(changes, cx));
        self.refresh_peek(cx);
        if !edits.is_empty() {
            self.show_edits(&edits, cx);
            self.tell_tried_file(cx);
            self.desktop_programs
                .update(cx, DesktopPrograms::look_again);
        }
        self.live.list_changes(cx);
        self.remember_progress();
        // Also without edits: a merge can change what uses what.
        self.regroup(cx);
        cx.notify();
        Ok(())
    }

    fn show_edits(&mut self, edits: &[Edit], cx: &mut Context<Self>) {
        let live = &mut self.live;
        let edited: HashSet<String> = edits.iter().map(|edit| edit.path.clone()).collect();
        let before = live.diff.read(cx).files().to_vec();
        let whole = in_order(&live.changes, &live.files);
        self.comments
            .update(cx, |comments, cx| comments.follow_code(whole, cx));
        let shown = live.shown_files();
        if let Some(peek) = &mut self.peek {
            peek.under = peek
                .under
                .take()
                .and_then(|line| follow_line(&line, &before, &shown));
        }
        live.replace_files(&live.diff, shown, &edited, cx);
        live.refresh_own_page(&edited, cx);
        if let Some(edit) = live.find_edit_to_jump_to(edits) {
            if self.is_following {
                let lines_above = live.settings.lines_above_edit;
                live.diff
                    .update(cx, |diff, cx| jump_to_line(diff, &edit, lines_above, cx));
            }
            live.latest_edit = Some(edit);
        }
        self.link = None;
        self.hovered_links = None;
    }

    #[cfg(test)]
    pub(super) fn has_notice(&self) -> bool {
        self.notice.is_some() || self.not_refreshed.is_some()
    }

    pub(super) fn notify_about(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        cx.notify();
    }

    pub(super) fn pause_following(&mut self, cx: &mut Context<Self>) {
        if self.is_following {
            self.is_following = false;
            cx.notify();
        }
    }

    pub(super) fn set_following(&mut self, is_following: bool, cx: &mut Context<Self>) {
        if is_following {
            self.remember_spot(cx);
            self.show_all_changes(cx);
        }
        self.is_following = is_following;
        let live = &self.live;
        if let Some(latest_edit) = live.latest_edit.clone().filter(|_| is_following) {
            live.diff.update(cx, |diff, cx| {
                jump_to_line(diff, &latest_edit, live.settings.lines_above_edit, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn set_side_by_side(&mut self, is_on: bool, cx: &mut Context<Self>) {
        let live = &mut self.live;
        live.settings.side_by_side = is_on;
        for diff in live.diffs() {
            diff.update(cx, |diff, cx| diff.set_mode(diff_mode(is_on), cx));
        }
        self.remember(move |settings| settings.set_side_by_side(is_on), cx);
    }

    /// Comments and marks stay about the whole change.
    pub(super) fn set_hide_spaces(&mut self, is_on: bool, cx: &mut Context<Self>) {
        let live = &mut self.live;
        live.settings.hide_spaces = is_on;
        live.find_without_spaces();
        live.find_since_review();
        live.find_since_comments();
        live.refresh_diffs(cx);
        live.list_changes(cx);
        self.link = None;
        self.hovered_links = None;
        self.remember(move |settings| settings.set_hide_spaces(is_on), cx);
    }

    /// Saves how the reader likes to look at code.
    fn remember(
        &self,
        save: impl FnOnce(&SettingsFile) -> Result<(), SettingsError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let saving = self.settings.run(move |settings| save(settings));
        cx.spawn(async move |review, cx| {
            if let Err(error) = saving.await {
                let text = t!("review.not_remembered", reason = error.text()).to_string();
                let _ = review.update(cx, |review, cx| review.notify_about(text, cx));
            }
        })
        .detach();
        cx.notify();
    }

    /// For the mark above the code. A mark is for the whole file, so the reader first gets to see all of it.
    pub(super) fn toggle_seen(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.live.hides_unseen_code(path) {
            self.show_unseen_code(path, cx);
        } else {
            self.toggle_reviewed(path, cx);
        }
    }

    pub(super) fn show_unseen_code(&mut self, path: &str, cx: &mut Context<Self>) {
        self.show_file_in_group(path, cx);
        self.notify_about(t!("review.not_seen_yet", path = path).to_string(), cx);
    }

    pub(super) fn toggle_reviewed(&mut self, path: &str, cx: &mut Context<Self>) {
        let live = &self.live;
        let Some(change) = live.find_change(path) else {
            return;
        };
        let is_reviewed = live.reviewed.state_of(change) == ReviewState::Reviewed;
        self.set_reviewed(&[path.to_owned()], !is_reviewed, None, cx);
    }

    /// `click` is the same for all that one click on a group of several reviews marks.
    pub(super) fn set_reviewed(
        &mut self,
        paths: &[String],
        is_reviewed: bool,
        click: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let live = &mut self.live;
        let changes = paths.iter().filter_map(|path| live.find_change(path));
        let changes: Vec<FileChange> = changes.cloned().collect();
        let earlier = if is_reviewed {
            live.reviewed.mark(&changes)
        } else {
            live.reviewed.unmark(&changes)
        };
        self.finished = (is_reviewed && !changes.is_empty()).then(|| earlier.clone());
        let marked = self.finished.as_ref().map(|marked| marked.paths().count());
        let listed = self.live.listed.clone();
        self.side_panel.update(cx, |panel, cx| {
            panel.remember_marked(listed, marked, click, cx)
        });
        let save = move |reviewed: &mut ReviewedStore| {
            if is_reviewed {
                reviewed.mark(&changes)
            } else {
                reviewed.unmark(&changes)
            }
        };
        self.save_marks(paths, earlier, save, cx);
    }

    /// What is known now shows at once. When it can't be saved, `earlier` comes back.
    pub(super) fn save_marks(
        &mut self,
        paths: &[String],
        earlier: EarlierMarks,
        save: impl FnOnce(&mut ReviewedStore) -> Result<(), DatabaseError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let saving = self.reviewed.run(save);
        self.show_marks(paths, cx);
        self.pause_following(cx);

        let paths = paths.to_vec();
        cx.spawn(async move |review, cx| {
            let Err(error) = saving.await else {
                return;
            };
            let _ = review.update(cx, |review, cx| {
                review.live.reviewed.put_back(earlier);
                review.finished = None;
                let listed = review.live.listed.clone();
                review.side_panel.update(cx, |panel, cx| {
                    panel.remember_marked(listed, None, None, cx)
                });
                review.show_marks(&paths, cx);
                let text = t!("review.not_marked", reason = error.text());
                review.notify_about(text.to_string(), cx);
            });
        })
        .detach();
    }

    fn show_marks(&mut self, paths: &[String], cx: &mut Context<Self>) {
        let live = &mut self.live;
        for path in paths {
            live.shown_whole.remove(path);
        }
        live.fold(paths.iter().filter_map(|path| live.find_change(path)), cx);
        live.find_since_review();
        live.refresh_own_page(&paths.iter().cloned().collect(), cx);
        live.list_changes(cx);
        // Also for a mark in the list beside another review.
        self.save_progress();
        cx.notify();
    }
}

fn find_work_of_agent(
    read: &ReadChanges,
    arrangements: Arrangements,
    summaries: Summaries,
) -> FromAgent {
    FromAgent {
        arrangements,
        summaries,
        worktree: read.worktree.clone(),
        branch: read.source.branch.clone(),
    }
}

fn find_comments(read: &ReadChanges, store: CommentStore, discussions: Discussions) -> SavedIn {
    let source = &read.source;
    SavedIn {
        store,
        discussions,
        worktree: read.worktree.clone(),
        root: source.root.clone(),
        code: ShownCode {
            version: source.version.clone(),
            branch: source.branch.clone(),
        },
        known_version: None,
        reads: 0,
    }
}
