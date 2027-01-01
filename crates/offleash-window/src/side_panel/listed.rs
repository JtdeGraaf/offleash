//! What one review has for the list beside it.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::diff::DiffFileStatus;
use gpui_kit::{Context, EventEmitter, SharedString};
use offleash_core::comments::Comment;
use offleash_core::groups::GroupKind;
use offleash_core::named_places::LinkedText;
use offleash_core::reviewed::ReviewState;
use offleash_core::sessions::SessionStatus;
use offleash_core::settings::FileListSettings;
use offleash_core::version::Version;

use crate::background::run_in_background;
use crate::comments::CommentChange;
use crate::jump::Step;

/// The groups to review, the changed files, the comments, and all files of the repository.
pub struct ListedReview {
    root: PathBuf,
    version: Version,
    /// Null when a commit is checked out.
    pub(super) branch: Option<String>,
    pub(super) is_on_screen: bool,
    /// In the order to review them.
    pub(super) groups: Rc<[ListedGroup]>,
    pub(super) page: ListedPage,
    /// The one the reader is at. Null when the page has no files.
    pub(super) file: Option<SharedString>,
    /// Whether the review has code of a web app.
    pub(super) has_pages: bool,
    pub(super) changes: Rc<[ListedChange]>,
    pub(super) comments: Vec<Comment>,
    /// Null without one.
    pub(super) pull_request: Option<ListedPullRequest>,
    /// What the session that gets the comments does. Null when that is not known.
    pub(super) session: Option<SessionStatus>,
    /// What the user can say to an agent that doesn't know about the comments yet.
    pub(super) request: String,
    /// Whether the comments are for a pull request of someone else.
    pub(super) is_someone_elses: bool,
    /// Empty until the reader asks for them.
    pub(super) files: Rc<[String]>,
    /// Whether the reader looks at all files, so they have to be read again after a change.
    lists_files: bool,
}

#[derive(Debug, Clone)]
pub struct ListedChange {
    pub path: SharedString,
    pub added: usize,
    pub removed: usize,
    pub state: ReviewState,
    pub is_generated: bool,
    pub status: DiffFileStatus,
    /// Whether there is anything to step to, such as a changed line.
    pub has_stop: bool,
}

/// How much was said on a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListedPullRequest {
    /// Not resolved yet.
    pub open: usize,
    /// Since the user last looked.
    pub new: usize,
}

/// Files to read as one piece.
#[derive(Debug, Clone)]
pub struct ListedGroup {
    pub kind: GroupKind,
    /// Its place in the order to read them. Null when it has none, such as for documentation.
    pub number: Option<usize>,
    pub title: SharedString,
    pub folder: SharedString,
    /// What an AI tool wrote about it.
    pub note: Option<LinkedText>,
    pub files: Vec<ListedChange>,
}

/// What is on screen next to the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListedPage {
    PullRequest,
    Overview,
    WebPages,
    Group(usize),
    AllChanges,
    SinceComments,
}

/// What the user does in the list with something of this review.
pub enum PanelEvent {
    CommentChosen(i64),
    CommentChanged(i64, CommentChange),
    PullRequestChosen,
    OverviewChosen,
    PagesChosen,
    GroupChosen(usize),
    GroupFileChosen(SharedString),
    /// With the number of the click, because one click can be for groups of several reviews.
    GroupReviewToggled(usize, usize),
    /// The next or previous change is in this group.
    GroupSteppedTo(usize, Step),
    /// Back to where the reader was in this review.
    ReturnWanted,
    /// Takes back the last marks.
    UndoWanted {
        shows_files: bool,
    },
    SendWanted,
    ChangeChosen(SharedString),
    FileChosen(SharedString),
    ReviewToggled(SharedString),
    ListChanged(FileListSettings),
}

impl EventEmitter<PanelEvent> for ListedReview {}

impl PanelEvent {
    /// Whether the user wants to see something else, which can be in a review that is not on screen.
    pub fn goes_somewhere(&self) -> bool {
        !matches!(
            self,
            Self::CommentChanged(..)
                | Self::GroupReviewToggled(..)
                | Self::UndoWanted { shows_files: false }
                | Self::SendWanted
                | Self::ReviewToggled(_)
                | Self::ListChanged(_)
        )
    }
}

impl ListedChange {
    pub fn is_reviewed(&self) -> bool {
        self.state == ReviewState::Reviewed
    }
}

impl ListedGroup {
    pub(super) fn is_in_one_folder(&self) -> bool {
        let folder_of = |file: &ListedChange| {
            file.path
                .rsplit_once('/')
                .map(|(folder, _)| folder.to_owned())
        };
        let mut folders = self.files.iter().map(folder_of);
        let first = folders.next();
        folders.all(|folder| Some(folder) == first)
    }

    /// Nobody has to read generated files, so they don't count.
    fn to_review(&self) -> impl Iterator<Item = &ListedChange> {
        self.files.iter().filter(|file| !file.is_generated)
    }

    pub fn count(&self) -> usize {
        self.to_review().count()
    }

    pub fn reviewed(&self) -> usize {
        self.to_review().filter(|file| file.is_reviewed()).count()
    }

    pub fn is_reviewed(&self) -> bool {
        if self.count() > 0 {
            return self.reviewed() == self.count();
        }
        // Just after an edit a group can be empty for a moment.
        !self.files.is_empty() && self.files.iter().all(ListedChange::is_reviewed)
    }

    /// Whether stepping through the changes stops here.
    pub(super) fn has_stop(&self) -> bool {
        self.to_review()
            .any(|file| file.has_stop && !file.is_reviewed())
    }

    pub fn has_changed_since(&self) -> bool {
        let mut states = self.files.iter().map(|file| file.state);
        states.any(|state| state == ReviewState::ChangedSince)
    }

    pub fn added(&self) -> usize {
        self.files.iter().map(|file| file.added).sum()
    }

    pub fn removed(&self) -> usize {
        self.files.iter().map(|file| file.removed).sum()
    }
}

impl ListedReview {
    pub fn new(root: PathBuf, version: Version, branch: Option<String>) -> Self {
        Self {
            root,
            version,
            branch,
            is_on_screen: false,
            groups: Rc::new([]),
            page: ListedPage::Overview,
            file: None,
            has_pages: false,
            changes: Rc::new([]),
            comments: Vec::new(),
            pull_request: None,
            session: None,
            request: String::new(),
            is_someone_elses: false,
            files: Rc::new([]),
            lists_files: false,
        }
    }

    pub fn set_on_screen(&mut self, is_on_screen: bool, cx: &mut Context<Self>) {
        self.is_on_screen = is_on_screen;
        cx.notify();
    }

    pub fn show_changes(&mut self, changes: Vec<ListedChange>, cx: &mut Context<Self>) {
        self.changes = changes.into();
        if self.lists_files {
            self.read_files(cx);
        }
        cx.notify();
    }

    pub fn show_file(&mut self, file: Option<SharedString>, cx: &mut Context<Self>) {
        if self.file != file {
            self.file = file;
            cx.notify();
        }
    }

    pub fn show_pages(&mut self, has_pages: bool, cx: &mut Context<Self>) {
        if self.has_pages != has_pages {
            self.has_pages = has_pages;
            cx.notify();
        }
    }

    pub fn show_groups(
        &mut self,
        groups: Rc<[ListedGroup]>,
        page: ListedPage,
        cx: &mut Context<Self>,
    ) {
        self.groups = groups;
        self.page = page;
        cx.notify();
    }

    pub fn show_comments(
        &mut self,
        comments: Vec<Comment>,
        session: Option<SessionStatus>,
        request: String,
        is_someone_elses: bool,
        cx: &mut Context<Self>,
    ) {
        self.is_someone_elses = is_someone_elses;
        self.comments = comments;
        self.session = session;
        self.request = request;
        cx.notify();
    }

    pub fn is_at_pull_request(&self) -> bool {
        matches!(self.page, ListedPage::PullRequest)
    }

    pub fn has_reviewed_files(&self) -> bool {
        self.groups.iter().any(|group| group.reviewed() > 0)
    }

    pub fn show_pull_request(
        &mut self,
        pull_request: Option<ListedPullRequest>,
        cx: &mut Context<Self>,
    ) {
        if self.pull_request != pull_request {
            self.pull_request = pull_request;
            cx.notify();
        }
    }

    pub(super) fn list_files(&mut self, lists_files: bool, cx: &Context<Self>) {
        self.lists_files = lists_files;
        if lists_files {
            self.read_files(cx);
        }
    }

    fn read_files(&self, cx: &Context<Self>) {
        let (root, version) = (self.root.clone(), self.version.clone());
        cx.spawn(async move |listed, cx| {
            let files = run_in_background(cx, move || version.list_files(&root)).await;
            // When git fails, such as for a deleted worktree, the last list stays.
            if let Ok(files) = files {
                let _ = listed.update(cx, |listed, cx| {
                    listed.files = files.into();
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
