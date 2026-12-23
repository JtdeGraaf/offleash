mod arranging;
mod bar;
mod comparing;
mod groups;
mod links;
mod live;
mod loaded;
mod moved;
mod navigation;
mod overview;
mod past;
mod searching;
mod stepping;
mod view;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, SharedString, Task,
};
use offleash_core::branches::{BranchPlace, Branches};
use offleash_core::inbox::Worktree;
use offleash_core::look::Comparison;
use offleash_core::sessions::LinkedSession;
use offleash_core::version::Version;
use offleash_core::window::WindowRequest;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::comments::Comments;
use crate::error_text::ErrorText as _;
use crate::inbox::worktree_name;
use crate::review::comparing::Pickers;
use crate::review::links::Links;
use crate::review::live::{Opening, ReviewError, read_first};
use crate::review::loaded::LoadedEvent;

pub use crate::review::comparing::ComparisonChosen;
pub use crate::review::loaded::LoadedReview;
pub use crate::review::stepping::Step;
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
    notice: Option<SharedString>,
    is_on_screen: bool,
    focus: FocusHandle,
    _reading: Task<()>,
}

enum Content {
    /// That it is being read, or why it can't be.
    Message(SharedString),
    Changes(Entity<LoadedReview>),
}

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

    /// A branch, looked at from `folder` when it is not checked out.
    pub fn at_place(folder: PathBuf, branch: String, place: BranchPlace) -> Self {
        let (version, base) = match place {
            BranchPlace::Worktree(worktree) => return Self::from(&worktree),
            BranchPlace::Git { version, base } => (version, base),
        };
        let repository = folder.file_name().unwrap_or(folder.as_os_str());
        // What it is called here, such as `origin/login`.
        let branch = version.branch().map_or(branch, str::to_owned);
        Self {
            repository: repository.to_string_lossy().into_owned().into(),
            folder,
            name: branch.clone().into(),
            branch: Some(branch),
            version,
            base,
            place: None,
        }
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
        let (folder, branch) = (opened.folder.clone(), opened.branch.clone());
        let review = Self {
            links: Links::keep_reading(&data_folder, folder, branch, cx),
            data_folder,
            about: opened,
            content: Content::Message(t!("review.loading").to_string().into()),
            branches: None,
            pickers: None,
            next_in_stack: None,
            choosing: None,
            notice: None,
            is_on_screen: false,
            focus: cx.focus_handle(),
            _reading: reading,
        };
        review.read_branches(cx);
        review
    }

    fn start(&mut self, read: Result<Opening, ReviewError>, cx: &mut Context<Self>) {
        cx.notify();
        let place = self.about.place.take();
        let (read, files, events) = match read {
            Ok(Opening::Read(read, files, events)) => (*read, files, events),
            Ok(Opening::Moved(worktree)) => {
                let opened = Opened::from(&worktree);
                cx.emit(WorktreeMoved(Opened { place, ..opened }));
                return;
            }
            Err(error) => {
                self.content = Content::Message(error.text().into());
                return;
            }
        };
        let focus = self.focus.clone();
        let loaded = cx.new(|cx| LoadedReview::new(read, files, events, focus, cx));
        // The bar shows what is possible now, and the tab how many answers there are.
        cx.observe(&loaded, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&loaded, |review, _, event, cx| match event {
            LoadedEvent::Moved(worktree) => cx.emit(WorktreeMoved(Opened::from(worktree))),
            LoadedEvent::BranchChosen(name, place) => {
                review.choose_branch(name.clone(), place.clone(), cx);
            }
        })
        .detach();
        loaded.update(cx, |loaded, cx| {
            loaded.next_in_stack = self.next_in_stack.clone();
            loaded.set_on_screen(self.is_on_screen, cx);
            if let Some(place) = place {
                loaded.show_place(place, cx);
            }
        });
        self.content = Content::Changes(loaded);
    }

    fn loaded(&self) -> Option<&Entity<LoadedReview>> {
        match &self.content {
            Content::Message(_) => None,
            Content::Changes(loaded) => Some(loaded),
        }
    }

    fn comments<'a>(&self, cx: &'a App) -> Option<&'a Comments> {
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

    #[cfg(test)]
    pub fn has_notice(&self, cx: &App) -> bool {
        let loaded = self.loaded();
        self.notice.is_some() || loaded.is_some_and(|loaded| loaded.read(cx).notice.is_some())
    }

    #[cfg(test)]
    pub fn has_problem_with_comments(&self, cx: &App) -> bool {
        self.comments(cx)
            .is_some_and(|comments| comments.problem().is_some())
    }

    #[cfg(test)]
    pub fn has_failed(&self) -> bool {
        let loading = t!("review.loading");
        matches!(&self.content, Content::Message(text) if *text != loading.as_ref())
    }

    #[cfg(test)]
    pub fn count_files(&self, cx: &App) -> usize {
        let loaded = self.loaded();
        loaded.map_or(0, |loaded| loaded.read(cx).live.files.len())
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

    pub fn count_answered(&self, cx: &App) -> usize {
        self.comments(cx).map_or(0, Comments::count_answered)
    }

    pub fn set_on_screen(&mut self, is_on_screen: bool, cx: &mut Context<Self>) {
        self.is_on_screen = is_on_screen;
        if let Some(loaded) = self.loaded() {
            loaded.update(cx, |loaded, cx| loaded.set_on_screen(is_on_screen, cx));
        }
        cx.notify();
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
