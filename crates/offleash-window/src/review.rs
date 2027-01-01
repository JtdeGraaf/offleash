mod arranging;
mod bar;
mod comparing;
mod conversation;
mod enlarging;
mod groups;
mod linked_text;
mod links;
mod live;
mod loaded;
mod marks;
mod moved;
mod navigation;
mod outline;
mod overview;
mod parts;
mod past;
mod previews;
mod searching;
mod since_comments;
mod stepping;
mod summary;
mod view;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle, InteractiveElement as _,
    SharedString, Task,
};
use offleash_core::branches::{BranchPlace, Branches, find_branch};
#[cfg(test)]
use offleash_core::comments::AnswerOrder;
use offleash_core::comments::CommentCounts;
use offleash_core::git::GitError;
use offleash_core::inbox::{Worktree, find_worktree};
use offleash_core::look::Comparison;
use offleash_core::open_tabs::{SavedTab, SavedTogether};
use offleash_core::pull_requests::Code;
use offleash_core::sessions::LinkedSession;
use offleash_core::settings::Settings;
use offleash_core::version::Version;
use offleash_core::window::WindowRequest;

use crate::background::run_in_background;
use crate::comments::Comments;
use crate::error_text::ErrorText as _;
use crate::inbox::worktree_name;
use crate::pull_requests::PullRequestInReview;
use crate::review::comparing::Pickers;
use crate::review::links::Links;
use crate::review::live::{Opening, ReviewError, read_first};
use crate::review::loaded::LoadedEvent;
use crate::side_panel::{ListedReview, SidePanel};
use crate::web_pages::AgentShows;

pub use crate::review::comparing::ComparisonChosen;
pub use crate::review::loaded::LoadedReview;
use crate::review::view::KEY_CONTEXT;
pub use crate::review::view::bind_keys;

/// Everything a branch changed since it left its base, kept up to date while someone works in its worktree.
pub struct Review {
    data_folder: Arc<Path>,
    about: Opened,
    content: Content,
    /// Waits here until the lists to choose from are made.
    branches: Option<Branches>,
    pickers: Option<Pickers>,
    /// The branch that is built right on top of this one.
    next_in_stack: Option<String>,
    choosing: Option<Task<()>>,
    links: Links,
    pull_request: Entity<PullRequestInReview>,
    notice: Option<SharedString>,
    is_on_screen: bool,
    /// The comment to go to when the changes are read.
    wants_comment: Option<i64>,
    /// So the keys work in a tab that has nothing to show yet.
    wants_focus: bool,
    focus: FocusHandle,
    _reading: Task<()>,
}

enum Content {
    Loading,
    /// Why it can't be read.
    Failed(SharedString),
    Changes(Entity<LoadedReview>),
}

impl EventEmitter<ComparisonChosen> for Review {}
impl EventEmitter<WorktreeMoved> for Review {}
impl EventEmitter<NextReviewWanted> for Review {}
impl EventEmitter<AgentShows> for Review {}
impl EventEmitter<ScreenWanted> for Review {}

/// The user chose something of this review in the list beside another one.
pub struct ScreenWanted;

/// The user is done here.
pub struct NextReviewWanted;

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

impl ShownPlace {
    pub fn path(&self) -> &str {
        &self.path
    }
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

    /// What was open before a restart, with the worktree it was opened from.
    pub fn find_again(
        saved: SavedTab,
        settings: &Settings,
    ) -> Result<(OpenedFrom, Self), GitError> {
        let worktree = find_worktree(&saved.folder, settings)?;
        let from = OpenedFrom::from(&worktree);
        let there = Self::from(&worktree);
        let opened = match saved.branch {
            Some(name) if !saved.is_checked_out => {
                match find_branch(&saved.folder, Some(&name), settings)? {
                    BranchPlace::Worktree(worktree) => Self::from(&worktree),
                    BranchPlace::Git { version, .. } => Self {
                        name: name.clone().into(),
                        branch: Some(name),
                        version,
                        ..there
                    },
                }
            }
            // Another branch is checked out by now, which has a base of its own.
            branch if branch != there.branch => return Ok((from, there)),
            _ => there,
        };
        let opened = Self {
            base: saved.base,
            ..opened
        };
        Ok((opened.checked_out().unwrap_or(from), opened))
    }

    fn comparison(&self) -> Comparison {
        Comparison {
            folder: self.folder.clone(),
            version: self.version.clone(),
            branch: self.branch.clone(),
            base: self.base.clone(),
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

impl From<&Worktree> for OpenedFrom {
    fn from(worktree: &Worktree) -> Self {
        Self {
            folder: worktree.path.clone(),
            branch: worktree.branch.clone(),
        }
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
        let (read_from, comparison) = (data_folder.clone(), opened.comparison());
        let reading = cx.spawn(async move |review, cx| {
            let read = run_in_background(cx, move || read_first(read_from, &comparison)).await;
            let _ = review.update(cx, |review, cx| review.start(read, cx));
        });
        let folder = opened.folder.clone();
        let code = Code {
            folder: folder.clone(),
            branch: opened.branch.clone(),
        };
        let folder_of_data = data_folder.clone();
        let pull_request = cx.new(|_| PullRequestInReview::new(folder_of_data, code));
        cx.observe(&pull_request, |_, _, cx| cx.notify()).detach();
        let review = Self {
            links: Links::keep_reading(&data_folder, folder, cx),
            pull_request,
            data_folder,
            about: opened,
            content: Content::Loading,
            branches: None,
            pickers: None,
            next_in_stack: None,
            choosing: None,
            notice: None,
            is_on_screen: false,
            wants_comment: None,
            wants_focus: false,
            focus: cx.focus_handle(),
            _reading: reading,
        };
        review.read_branches(cx);
        review
    }

    fn start(&mut self, read: Result<Opening, ReviewError>, cx: &mut Context<Self>) {
        cx.notify();
        let place = self.about.place.take();
        let wanted = self.wants_comment.take();
        let (read, files, events) = match read {
            Ok(Opening::Read(read, files, events)) => (*read, files, events),
            Ok(Opening::Moved(worktree)) => {
                let opened = Opened::from(worktree.as_ref());
                cx.emit(WorktreeMoved(Opened { place, ..opened }));
                return;
            }
            Err(error) => {
                self.content = Content::Failed(error.text().into());
                return;
            }
        };
        let focus = self.focus.clone();
        let pull_request = self.pull_request.clone();
        let loaded = cx.new(|cx| LoadedReview::new(read, files, events, focus, pull_request, cx));
        // The bar shows what is possible now, and the tab how many answers there are.
        cx.observe(&loaded, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&loaded, |review, _, event, cx| match event {
            LoadedEvent::Moved(worktree) => cx.emit(WorktreeMoved(Opened::from(worktree))),
            LoadedEvent::BranchChosen(name, place) => {
                review.choose_branch(name.clone(), place.clone(), cx);
            }
            LoadedEvent::NextReviewWanted => cx.emit(NextReviewWanted),
            LoadedEvent::ScreenWanted => cx.emit(ScreenWanted),
            LoadedEvent::AgentShowsPages { is_reading } => cx.emit(AgentShows {
                is_reading: *is_reading,
            }),
        })
        .detach();
        loaded.update(cx, |loaded, cx| {
            loaded.next_in_stack = self.next_in_stack.clone();
            loaded.set_on_screen(self.is_on_screen, cx);
            if let Some(place) = place {
                loaded.show_place(place, cx);
            }
            loaded.wants_comment = wanted;
        });
        self.content = Content::Changes(loaded);
        self.tell_comments_about_session(cx);
    }

    fn loaded(&self) -> Option<&Entity<LoadedReview>> {
        match &self.content {
            Content::Loading | Content::Failed(_) => None,
            Content::Changes(loaded) => Some(loaded),
        }
    }

    /// False when there is none after the last one the reader went to.
    pub fn go_to_next_answer(&mut self, cx: &mut Context<Self>) -> bool {
        let loaded = self.loaded().cloned();
        loaded.is_some_and(|loaded| loaded.update(cx, |loaded, cx| loaded.go_to_next_answer(cx)))
    }

    /// False when there is no other one than the last the reader went to.
    pub fn go_to_first_answer(&mut self, cx: &mut Context<Self>) -> bool {
        let loaded = self.loaded().cloned();
        loaded.is_some_and(|loaded| loaded.update(cx, |loaded, cx| loaded.go_to_first_answer(cx)))
    }

    pub fn comments<'a>(&self, cx: &'a App) -> Option<&'a Comments> {
        Some(self.loaded()?.read(cx).comments().read(cx))
    }

    /// Goes to a line, or to the changes in a file. Without a place the review stays as it is.
    pub fn show_place(&mut self, place: Option<ShownPlace>, cx: &mut Context<Self>) {
        match (self.loaded(), place) {
            (_, None) => {}
            (None, place) => self.about.place = place,
            (Some(loaded), Some(place)) => {
                loaded.update(cx, |loaded, cx| loaded.show_place(place, cx));
            }
        }
    }

    pub fn go_to_comment(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded() else {
            self.wants_comment = Some(id);
            return;
        };
        loaded.update(cx, |loaded, cx| {
            loaded.wants_comment = Some(id);
            loaded.go_to_wanted_comment(cx);
        });
    }

    /// Whether it is the last one the reader went to.
    #[cfg(test)]
    pub fn has_seen_answer(&self, id: i64, cx: &App) -> bool {
        let Some(loaded) = self.loaded() else {
            return false;
        };
        let loaded = loaded.read(cx);
        let comment = loaded.comments().read(cx).find(id);
        comment.is_some_and(|comment| loaded.seen_answer == Some(AnswerOrder::of(comment)))
    }

    #[cfg(test)]
    pub fn has_notice(&self, cx: &App) -> bool {
        let loaded = self.loaded();
        self.notice.is_some() || loaded.is_some_and(|loaded| loaded.read(cx).has_notice())
    }

    #[cfg(test)]
    pub fn has_problem_with_comments(&self, cx: &App) -> bool {
        self.comments(cx)
            .is_some_and(|comments| comments.problem().is_some())
    }

    /// In all changes together, as they are on screen.
    #[cfg(test)]
    pub fn count_added_lines(&self, cx: &App) -> usize {
        let files = self
            .loaded()
            .map(|loaded| loaded.read(cx).live.shown_files());
        files.iter().flatten().map(|file| file.additions()).sum()
    }

    #[cfg(test)]
    pub fn shown_paths(&self, cx: &App) -> Vec<String> {
        let diff = self
            .loaded()
            .and_then(|loaded| loaded.read(cx).live.shown_diff());
        let files = diff.map(|diff| diff.read(cx).files());
        let files = files.into_iter().flatten();
        files.map(|file| file.path().to_string()).collect()
    }

    pub fn pull_request(&self) -> &Entity<PullRequestInReview> {
        &self.pull_request
    }

    #[cfg(test)]
    pub fn has_choice_of_groups(&self, cx: &App) -> bool {
        let loaded = self.loaded();
        loaded.is_some_and(|loaded| loaded.read(cx).live.has_arranged_groups())
    }

    #[cfg(test)]
    pub fn shows_own_groups(&self, cx: &App) -> bool {
        let loaded = self.loaded();
        loaded.is_some_and(|loaded| loaded.read(cx).live.shows_own_groups)
    }

    #[cfg(test)]
    pub fn can_ask_for_summary(&self, cx: &App) -> bool {
        self.loaded().is_some_and(|loaded| {
            let loaded = loaded.read(cx);
            loaded.text_to_ask_for_summary(&loaded.live, cx).is_some()
        })
    }

    #[cfg(test)]
    pub fn has_failed(&self) -> bool {
        matches!(self.content, Content::Failed(_))
    }

    #[cfg(test)]
    pub fn select_lines(&self, path: &'static str, first: usize, last: usize, cx: &mut App) {
        use gpui_kit::component::diff::{DiffLineRange, DiffSide};

        let live = &self.loaded().unwrap().read(cx).live;
        let diff = live.shown_diff().unwrap().clone();
        let lines = DiffLineRange::new(path, DiffSide::Modified, first, last);
        diff.update(cx, |diff, cx| diff.set_selected_lines(Some(lines), cx));
    }

    #[cfg(test)]
    pub fn count_files(&self, cx: &App) -> usize {
        let loaded = self.loaded();
        loaded.map_or(0, |loaded| loaded.read(cx).live.files.len())
    }

    /// Whether nothing is read any more: it could not be opened, or its worktree was deleted.
    pub fn has_ended(&self, cx: &App) -> bool {
        match &self.content {
            Content::Loading => false,
            Content::Failed(_) => true,
            Content::Changes(loaded) => loaded.read(cx).is_gone,
        }
    }

    pub fn shows(&self, opened: &Opened) -> bool {
        self.shows_branch(opened) && self.about.base == opened.base
    }

    /// Whatever it is compared with.
    pub fn shows_branch(&self, opened: &Opened) -> bool {
        self.about.folder == opened.folder
            && self.about.version == opened.version
            && self.about.branch == opened.branch
    }

    /// What it has for the list, and the list that it shares with others. Null until it is read.
    pub fn list(&self, cx: &App) -> Option<(Entity<ListedReview>, Option<Entity<SidePanel>>)> {
        let loaded = self.loaded()?.read(cx);
        Some((loaded.live.listed.clone(), loaded.shared_list().cloned()))
    }

    /// Null for a list of its own.
    pub fn share_list(&self, shared: Option<Entity<SidePanel>>, cx: &mut Context<Self>) {
        if let Some(loaded) = self.loaded() {
            loaded.update(cx, |loaded, cx| loaded.share_list(shared, cx));
        }
    }

    pub fn as_saved_tab(&self, together: Option<SavedTogether>) -> SavedTab {
        SavedTab {
            folder: self.about.folder.clone(),
            branch: self.about.branch.clone(),
            is_checked_out: self.about.version == Version::Worktree,
            base: self.about.base.clone(),
            together,
        }
    }

    pub fn repository(&self) -> &SharedString {
        &self.about.repository
    }

    /// The branch, or the folder when a commit is checked out.
    pub fn name(&self) -> &SharedString {
        &self.about.name
    }

    /// The AI session the comments go to.
    pub fn session(&self) -> Option<&LinkedSession> {
        self.links.session.as_ref()
    }

    pub fn count_comments(&self, cx: &App) -> CommentCounts {
        self.comments(cx).map(Comments::counts).unwrap_or_default()
    }

    /// To open it again after it was closed.
    pub fn opened(&self) -> &Opened {
        &self.about
    }

    pub fn set_on_screen(&mut self, is_on_screen: bool, cx: &mut Context<Self>) {
        self.is_on_screen = is_on_screen;
        self.wants_focus = is_on_screen;
        self.pull_request
            .update(cx, |shown, cx| shown.set_on_screen(is_on_screen, cx));
        if let Some(loaded) = self.loaded() {
            loaded.update(cx, |loaded, cx| loaded.set_on_screen(is_on_screen, cx));
        }
        cx.notify();
    }

    /// Makes the keys work for everything in `around`, so also while the focus is on a tab.
    pub fn with_keys(&self, around: Div, cx: &mut App) -> Div {
        let around = around.key_context(KEY_CONTEXT);
        match self.loaded() {
            Some(loaded) => loaded.update(cx, |_, cx| LoadedReview::with_keys(around, cx)),
            None => around,
        }
    }

    pub fn is_someone_elses(&self, cx: &App) -> bool {
        let comments = self.comments(cx);
        comments.is_some_and(|comments| comments.pull_request().is_some())
    }

    pub fn ask_to_save(&self, cx: &mut Context<Self>) {
        if let Some(loaded) = self.loaded() {
            let comments = loaded.read(cx).comments().clone();
            comments.update(cx, |comments, cx| comments.ask_to_save(cx));
        }
    }

    /// Whether the reader was asked to save the text as it is now.
    pub fn has_tried_to_leave(&self, cx: &App) -> bool {
        self.comments(cx).is_some_and(Comments::has_tried_to_leave)
    }

    pub fn is_writing(&self, cx: &App) -> bool {
        self.comments(cx)
            .is_some_and(|comments| comments.is_writing(cx))
    }
}
