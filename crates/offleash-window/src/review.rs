mod arranging;
mod comparing;
mod groups;
mod links;
mod live;
mod moved;
mod navigation;
mod overview;
mod past;
mod searching;
mod stepping;
mod view;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::diff::{DiffEvent, DiffLinePosition, DiffSide, DiffState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Pixels, SharedString, Task,
};
use offleash_core::branches::Branches;
use offleash_core::changes::FileChange;
use offleash_core::inbox::Worktree;
use offleash_core::reviewed::ReviewState;
use offleash_core::sessions::LinkedSession;
use offleash_core::settings::SettingsFile;
use offleash_core::version::Version;
use offleash_core::watch::{EditedPaths, WatchEvent};
use offleash_core::window::WindowRequest;
use rust_i18n::t;

use crate::comments::{Comments, SavedIn, follow_line};
use crate::error_text::ErrorText as _;
use crate::history::History;
use crate::inbox::worktree_name;
use crate::peek::Peek;
use crate::review::comparing::Pickers;
use crate::review::groups::Page;
use crate::review::links::Links;
use crate::review::live::{
    FirstLook, Latest, LatestLook, LiveChanges, Opening, ReviewError, Watched, diff_mode, in_order,
    look_first, new_diff, scroll_to_top,
};
use crate::review::navigation::{MadeRoom, Spot};
use crate::review::searching::Search;
use crate::review::stepping::CurrentChange;
use crate::side_panel::{PanelEvent, SidePanel};

pub use crate::review::comparing::ComparisonChosen;
pub use crate::review::live::{Source, jump_to_line};
pub use crate::review::stepping::Step;
pub use crate::review::view::bind_keys;

/// Everything a branch changed since it left its base, kept up to date while someone works in its worktree.
pub struct Review {
    data_folder: Arc<Path>,
    folder: PathBuf,
    repository: SharedString,
    name: SharedString,
    /// Null when a commit is checked out.
    branch: Option<String>,
    version: Version,
    base: String,
    /// Waits here until the lists to choose from are made.
    branches: Option<Branches>,
    pickers: Option<Pickers>,
    /// The branch that is built right on top of this one.
    next_in_stack: Option<String>,
    choosing: Option<Task<()>>,
    content: Content,
    comments: Entity<Comments>,
    links: Links,
    peek: Option<Peek>,
    /// The name under the pointer, when a click on it leads somewhere.
    link: Option<(DiffLinePosition, Range<usize>)>,
    /// The line under the pointer, with every name in it that leads somewhere.
    hovered_links: Option<(DiffLinePosition, Vec<Range<usize>>)>,
    current_change: Option<CurrentChange>,
    search: Option<Search>,
    /// Jumps to every new edit, until the reader takes over.
    is_following: bool,
    notice: Option<SharedString>,
    is_on_screen: bool,
    /// What the worktree is now, while a comment on what it was is being written.
    moved_to: Option<Opened>,
    history: History<Spot>,
    /// Null until the reader decides. Until then the width of the window does.
    shows_files: Option<bool>,
    focus: FocusHandle,
    /// So Page Down works right after opening a group.
    wants_focus_on_code: bool,
    had_draft: bool,
    regrouping: Option<Task<()>>,
    /// Something changed while the groups were being worked out.
    is_regrouping_late: bool,
    finding_origin: Option<Task<()>>,
    made_room: Option<MadeRoom>,
    /// How much of the window is below the last click, to see whether something fits there.
    room_below_click: Pixels,
    _arrangements: Option<Task<()>>,
    _updates: Task<()>,
}

/// After git failed, such as on a file that another program had open.
const TIME_UNTIL_RETRY: Duration = Duration::from_secs(2);

impl EventEmitter<ComparisonChosen> for Review {}
impl EventEmitter<WorktreeMoved> for Review {}

/// Another branch is checked out than the review is about, or its base is gone. This is what the worktree is now.
pub struct WorktreeMoved(pub Opened);

/// The branch to show.
#[derive(Clone)]
pub struct Opened {
    /// The worktree it was opened from, also when the branch is not checked out there.
    folder: PathBuf,
    repository: SharedString,
    /// The branch, or the folder when a commit is checked out.
    name: SharedString,
    branch: Option<String>,
    version: Version,
    base: String,
    pub place: Option<ShownPlace>,
}

/// The worktree a review is about. With another branch checked out it is about something else.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OpenedFrom {
    pub folder: PathBuf,
    pub branch: Option<String>,
}

/// A file to go to, and a line in it.
#[derive(Clone)]
pub struct ShownPlace {
    path: String,
    line: Option<usize>,
}

enum Content {
    Message(SharedString),
    Changes(Box<LiveChanges>),
}

impl Opened {
    /// What another program asked for.
    pub fn asked(worktree: &Worktree, request: WindowRequest) -> Self {
        let opened = Self::from(worktree);
        Self {
            base: request.base.unwrap_or(opened.base),
            place: request.path.map(|path| ShownPlace {
                path,
                line: request.line,
            }),
            ..opened
        }
    }

    /// The worktree with this branch. Null when it is not checked out.
    pub fn checked_out(&self) -> Option<OpenedFrom> {
        (self.version == Version::Worktree).then(|| OpenedFrom {
            folder: self.folder.clone(),
            branch: self.branch.clone(),
        })
    }
}

impl From<&Worktree> for Opened {
    fn from(worktree: &Worktree) -> Self {
        Self {
            folder: worktree.path.clone(),
            base: worktree.base.clone(),
            repository: SharedString::from(&worktree.repository),
            name: worktree_name(worktree),
            branch: worktree.branch.clone(),
            version: Version::Worktree,
            place: None,
        }
    }
}

impl Review {
    pub fn open(opened: Opened, data_folder: Arc<Path>, cx: &mut Context<Self>) -> Self {
        let Opened {
            folder,
            repository,
            name,
            branch,
            version,
            base,
            place,
        } = opened;
        let opened_folder = folder.clone();
        let (opened_version, own_branch) = (version.clone(), branch.clone());
        let compared_with = base.clone();
        let saved_in = data_folder.clone();
        let updates = cx.spawn(async move |review, cx| {
            let first_look = cx
                .background_spawn(async move {
                    look_first(
                        saved_in,
                        &folder,
                        opened_version,
                        own_branch,
                        &compared_with,
                    )
                })
                .await;
            let started = review.update(cx, |review, cx| {
                let first_look = match first_look {
                    Ok(Opening::Look(look)) => Ok(*look),
                    Ok(Opening::Moved(worktree)) => {
                        let opened = Opened::from(&worktree);
                        review.move_along(Opened { place, ..opened }, cx);
                        return None;
                    }
                    Err(error) => Err(error),
                };
                let started = review.start(first_look, cx);
                review.show_place(place, cx);
                started
            });
            let Ok(Some(watched)) = started else {
                return;
            };
            let mut unread = None;
            loop {
                let event = if unread.is_some() {
                    cx.background_executor().timer(TIME_UNTIL_RETRY).await;
                    watched.events.try_recv().ok()
                } else {
                    let Ok(event) = watched.events.recv().await else {
                        return;
                    };
                    Some(event)
                };
                let edited = match event {
                    Some(WatchEvent::Edited(paths)) => Some(paths),
                    Some(WatchEvent::Gone) => {
                        let _ = review.update(cx, |review, cx| {
                            review.notice = Some(t!("review.gone").to_string().into());
                            cx.notify();
                        });
                        return;
                    }
                    None => None,
                };
                let paths = match (unread.take(), edited) {
                    (Some(earlier), Some(later)) => EditedPaths::and(earlier, later),
                    (Some(paths), None) | (None, Some(paths)) => paths,
                    (None, None) => continue,
                };
                let source = watched.source.clone();
                let looked_at = paths.clone();
                let latest = cx
                    .background_spawn(async move { source.look_again(&looked_at) })
                    .await;
                let is_read = review.update(cx, |review, cx| match latest {
                    Ok(Latest::Look(look)) => {
                        let is_shown = review.take_over(look, cx);
                        review.remember_progress(cx);
                        is_shown
                    }
                    Ok(Latest::Moved(worktree)) => {
                        review.move_along(Opened::from(&worktree), cx);
                        true
                    }
                    Err(error) => {
                        review.notice = Some(error.text().into());
                        cx.notify();
                        false
                    }
                });
                match is_read {
                    Ok(true) => {}
                    // What is on screen stays, and these files are read again.
                    Ok(false) => unread = Some(paths),
                    Err(_) => return,
                }
            }
        });

        let comments = cx.new(|_| Comments::default());
        cx.observe(&comments, |review: &mut Self, comments, cx| {
            if let Content::Changes(live) = &review.content {
                let history = comments.read(cx).history();
                live.side_panel
                    .update(cx, |panel, cx| panel.show_comments(history, cx));
            }
            let has_draft = comments.read(cx).draft_line().is_some();
            // The keys do nothing while the closed text field has the focus.
            review.wants_focus_on_code |= review.had_draft && !has_draft;
            review.had_draft = has_draft;
            if let Some(opened) = review.moved_to.take() {
                review.move_along(opened, cx);
            }
            cx.notify();
        })
        .detach();
        let links = Links::keep_reading(&data_folder, opened_folder.clone(), branch.clone(), cx);
        let review = Self {
            data_folder,
            folder: opened_folder,
            repository,
            name,
            branch,
            version,
            base,
            branches: None,
            pickers: None,
            next_in_stack: None,
            choosing: None,
            content: Content::Message(t!("review.loading").to_string().into()),
            comments,
            links,
            peek: None,
            link: None,
            hovered_links: None,
            current_change: None,
            search: None,
            is_following: false,
            notice: None,
            is_on_screen: false,
            moved_to: None,
            history: History::default(),
            shows_files: None,
            focus: cx.focus_handle(),
            wants_focus_on_code: false,
            had_draft: false,
            regrouping: None,
            is_regrouping_late: false,
            finding_origin: None,
            made_room: None,
            room_below_click: Pixels::ZERO,
            _arrangements: None,
            _updates: updates,
        };
        review.read_branches(cx);
        review
    }

    #[cfg(test)]
    pub fn has_notice(&self) -> bool {
        self.notice.is_some()
    }

    #[cfg(test)]
    pub fn has_failed(&self) -> bool {
        let loading = t!("review.loading");
        matches!(&self.content, Content::Message(text) if *text != loading.as_ref())
    }

    #[cfg(test)]
    pub fn count_files(&self, _: &App) -> usize {
        match &self.content {
            Content::Message(_) => 0,
            Content::Changes(live) => live.files.len(),
        }
    }

    fn opened(&self) -> Opened {
        Opened {
            folder: self.folder.clone(),
            repository: self.repository.clone(),
            name: self.name.clone(),
            branch: self.branch.clone(),
            version: self.version.clone(),
            base: self.base.clone(),
            place: None,
        }
    }

    pub fn shows(&self, opened: &Opened) -> bool {
        self.shows_branch(opened) && self.base == opened.base
    }

    /// Whatever it is compared with.
    pub fn shows_branch(&self, opened: &Opened) -> bool {
        self.folder == opened.folder
            && self.version == opened.version
            && self.branch == opened.branch
    }

    pub fn repository(&self) -> &SharedString {
        &self.repository
    }

    /// The branch, or the folder when a commit is checked out.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The AI session the comments go to.
    pub fn session(&self) -> Option<&LinkedSession> {
        self.links.session.as_ref()
    }

    pub fn count_answered(&self, cx: &App) -> usize {
        self.comments.read(cx).count_answered()
    }

    pub fn set_on_screen(&mut self, is_on_screen: bool, cx: &mut Context<Self>) {
        self.is_on_screen = is_on_screen;
        // So the keys work right away.
        self.wants_focus_on_code = is_on_screen && !self.is_writing(cx);
        self.remember_progress(cx);
        cx.notify();
    }

    /// For the inbox, which shows nothing about it when this fails. Changes nobody looked at don't count as seen.
    fn remember_progress(&self, cx: &App) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        if self.is_on_screen {
            live.remember_progress(cx);
        }
    }

    /// Shows what the worktree is now, but never with a comment that isn't saved.
    fn move_along(&mut self, opened: Opened, cx: &mut Context<Self>) {
        if self.is_writing(cx) {
            let text = t!("review.moved", name = opened.name, base = opened.base);
            self.notice = Some(text.to_string().into());
            self.moved_to = Some(opened);
            cx.notify();
        } else {
            cx.emit(WorktreeMoved(opened));
        }
    }

    pub fn ask_to_save(&mut self, cx: &mut Context<Self>) {
        self.comments
            .update(cx, |comments, cx| comments.ask_to_save(cx));
    }

    /// Whether the reader was asked to save the text as it is now.
    pub fn has_tried_to_leave(&self, cx: &App) -> bool {
        self.comments.read(cx).has_tried_to_leave()
    }

    pub fn is_writing(&self, cx: &App) -> bool {
        self.comments.read(cx).is_writing(cx)
    }

    /// Gives back what to wait for, when new edits can be noticed.
    fn start(
        &mut self,
        first_look: Result<FirstLook, ReviewError>,
        cx: &mut Context<Self>,
    ) -> Option<Watched> {
        cx.notify();
        let look = match first_look {
            Ok(look) => look,
            Err(error) => {
                self.content = Content::Message(error.text().into());
                return None;
            }
        };
        let shown = in_order(&look.changes, &look.files);
        let saved_in = SavedIn {
            store: look.comments,
            worktree: look.worktree.clone(),
            root: look.source.root.clone(),
            version: look.source.version.clone(),
            branch: self.branch.clone(),
        };
        let files = shown.clone();
        let refresh_time = Duration::from_millis(look.settings.refresh_milliseconds);
        self.comments.update(cx, |comments, cx| {
            comments.connect(saved_in, files, refresh_time, cx);
        });
        let diff = cx.new(|cx| new_diff(shown, &look.settings, cx));
        Self::listen_to(&diff, cx);
        let (root, version) = (look.source.root.clone(), look.source.version.clone());
        let branch = self.branch.clone();
        let side_panel = cx.new(|_| SidePanel::new(root, version, branch));
        cx.subscribe(&side_panel, |review, _, event, cx| match event {
            PanelEvent::ChangeChosen(path) => review.show_change(path, cx),
            PanelEvent::FileChosen(path) => review.open_file(path, cx),
            PanelEvent::ReviewToggled(path) => review.toggle_reviewed(path, cx),
            PanelEvent::CommentChosen(id) => review.show_comment(*id, cx),
            PanelEvent::CommentChanged(id, change) => {
                review
                    .comments
                    .update(cx, |comments, cx| comments.change(*id, *change, cx));
            }
            PanelEvent::OverviewChosen => review.show_overview(cx),
            PanelEvent::GroupChosen(number) => review.show_group(*number, cx),
            PanelEvent::GroupFileChosen(path) => review.show_file_in_group(path, cx),
            PanelEvent::GroupReviewToggled(number) => review.toggle_group_reviewed(*number, cx),
        })
        .detach();
        let mut live = LiveChanges {
            root: look.source.root.clone(),
            source: look.source.clone(),
            index: Arc::new(look.index),
            changes: look.changes,
            files: look.files,
            groups: look.grouped.grouping.groups,
            easy_to_miss_paths: look.grouped.grouping.easy_to_miss,
            missing: look.grouped.missing,
            moved: look.grouped.moved,
            arrangements: look.arrangements,
            worktree: look.worktree,
            arranged: look.arranged,
            shows_own_groups: false,
            listed_groups: Rc::new([]),
            easy_to_miss: Vec::new(),
            page: Page::Overview,
            diff,
            side_panel,
            reviewed: look.reviewed,
            reviewed_paths: Default::default(),
            since_review: HashMap::new(),
            shown_whole: HashSet::new(),
            latest_edit: None,
            code_version: Default::default(),
            settings: look.settings,
        };
        live.find_since_review();
        for change in live.changes.files() {
            live.fold(change, cx);
        }
        live.list_changes(cx);
        // Folding moves the view.
        scroll_to_top(&live.diff, cx);
        let history = self.comments.read(cx).history();
        live.side_panel
            .update(cx, |panel, cx| panel.show_comments(history, cx));
        self.content = Content::Changes(Box::new(live));
        self.remember_progress(cx);
        // What was asked while there was only a message is forgotten by now.
        self.wants_focus_on_code = self.is_on_screen;
        // A branch in git stays as it is.
        let watch = look.watch?;
        self.follow_arrangements(cx);
        match watch {
            Ok((watch, events)) => Some(Watched {
                source: look.source,
                events,
                _watch: watch,
            }),
            Err(reason) => {
                self.notice = Some(t!("review.not_watched", reason = reason).to_string().into());
                None
            }
        }
    }

    fn listen_to(diff: &Entity<DiffState>, cx: &mut Context<Self>) {
        cx.subscribe(diff, |review, _, event, cx| match event {
            DiffEvent::Scrolled => review.pause_following(cx),
            DiffEvent::SelectionEnded(lines) => review.toggle_origin(lines, cx),
            _ => {}
        })
        .detach();
    }

    /// False when it could not be shown.
    fn take_over(&mut self, latest: LatestLook, cx: &mut Context<Self>) -> bool {
        let Content::Changes(live) = &mut self.content else {
            return true;
        };
        cx.notify();
        let edits = match live.take_over(latest) {
            Ok(edits) => edits,
            Err(error) => {
                self.notice = Some(error.text().into());
                return false;
            }
        };
        self.notice = None;
        self.moved_to = None;
        let edited: HashSet<String> = edits.iter().map(|edit| edit.path.clone()).collect();
        if let Some(peek) = &mut self.peek {
            peek.content.refresh(&live.source, cx);
        }
        if edits.is_empty() {
            live.list_changes(cx);
            // A merge can change what uses what.
            self.regroup(cx);
            return true;
        }

        let generated: HashSet<&str> = live
            .changes
            .files()
            .iter()
            .filter(|change| change.is_generated)
            .map(|change| change.path.as_str())
            .collect();
        // An edit in a generated file is nothing to jump to.
        let new_edit = edits.iter().find_map(|edit| {
            let line = edit
                .line
                .filter(|_| !generated.contains(edit.path.as_str()))?;
            Some(DiffLinePosition::new(
                edit.path.clone(),
                DiffSide::Modified,
                line,
            ))
        });
        let before = live.diff.read(cx).files().to_vec();
        let shown = in_order(&live.changes, &live.files);
        self.comments
            .update(cx, |comments, _| comments.follow_code(shown.clone()));
        if let Some(peek) = &mut self.peek {
            peek.under = peek
                .under
                .take()
                .and_then(|line| follow_line(&line, &before, &shown));
        }
        let followed_edit = new_edit.clone().filter(|_| self.is_following);
        live.latest_edit = new_edit.or(live.latest_edit.take());
        live.replace_files(&live.diff, shown, &edited, cx);
        live.refresh_group(&edited, cx);
        if let Some(edit) = followed_edit {
            let lines_above = live.settings.lines_above_edit;
            live.diff
                .update(cx, |diff, cx| jump_to_line(diff, &edit, lines_above, cx));
        }
        live.list_changes(cx);
        self.link = None;
        self.hovered_links = None;
        self.regroup(cx);
        true
    }

    fn pause_following(&mut self, cx: &mut Context<Self>) {
        if self.is_following {
            self.is_following = false;
            cx.notify();
        }
    }

    fn set_following(&mut self, is_following: bool, cx: &mut Context<Self>) {
        if is_following {
            self.remember_spot(cx);
            self.show_all_changes(cx);
        }
        self.is_following = is_following;
        if let Content::Changes(live) = &self.content
            && let Some(latest_edit) = live.latest_edit.clone().filter(|_| is_following)
        {
            live.diff.update(cx, |diff, cx| {
                jump_to_line(diff, &latest_edit, live.settings.lines_above_edit, cx);
            });
        }
        cx.notify();
    }

    fn set_side_by_side(&mut self, is_on: bool, cx: &mut Context<Self>) {
        let Content::Changes(live) = &mut self.content else {
            return;
        };
        live.settings.side_by_side = is_on;
        for diff in live.diffs() {
            diff.update(cx, |diff, cx| diff.set_mode(diff_mode(is_on), cx));
        }
        let saved = SettingsFile::in_folder(&self.data_folder).set_side_by_side(is_on);
        if let Err(error) = saved {
            let text = t!("review.not_remembered", reason = error.text()).to_string();
            self.notice = Some(text.into());
        }
        cx.notify();
    }

    fn toggle_reviewed(&mut self, path: &str, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let Some(change) = live.find_change(path) else {
            return;
        };
        let is_reviewed = live.reviewed.state_of(change) == ReviewState::Reviewed;
        self.set_reviewed(&[path.to_owned()], !is_reviewed, cx);
    }

    fn set_reviewed(&mut self, paths: &[String], is_reviewed: bool, cx: &mut Context<Self>) {
        let Content::Changes(live) = &mut self.content else {
            return;
        };
        let changes: Vec<&FileChange> = paths
            .iter()
            .filter_map(|path| live.changes.files().iter().find(|one| one.path == *path))
            .collect();
        let result = if is_reviewed {
            live.reviewed.mark(&changes)
        } else {
            live.reviewed.unmark(&changes)
        };
        if let Err(error) = result {
            let text = t!("review.not_marked", reason = error.text()).to_string();
            self.notice = Some(text.into());
        }
        for path in paths {
            live.shown_whole.remove(path);
            if let Some(change) = live.find_change(path) {
                live.fold(change, cx);
            }
        }
        live.find_since_review();
        live.refresh_group(&paths.iter().cloned().collect(), cx);
        live.list_changes(cx);
        self.remember_progress(cx);
        self.pause_following(cx);
        cx.notify();
    }
}
