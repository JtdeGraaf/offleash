mod arranging;
mod groups;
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
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::diff::{DiffEvent, DiffLinePosition, DiffSide, DiffState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Pixels, SharedString, Task,
};
use offleash_core::changes::FileChange;
use offleash_core::inbox::Worktree;
use offleash_core::reviewed::ReviewState;
use offleash_core::settings::SettingsFile;
use offleash_core::watch::WatchEvent;
use offleash_core::window::WindowRequest;
use rust_i18n::t;

use crate::comments::{Comments, SavedIn, follow_line};
use crate::error_text::ErrorText as _;
use crate::history::History;
use crate::inbox::worktree_name;
use crate::peek::Peek;
use crate::review::groups::Page;
use crate::review::live::{
    FirstLook, LatestLook, LiveChanges, ReviewError, Watched, diff_mode, in_order, jump_to_line,
    look_first, new_diff, scroll_to_top,
};
use crate::review::navigation::Spot;
use crate::review::searching::Search;
use crate::review::stepping::CurrentChange;
use crate::side_panel::{PanelEvent, SidePanel};

pub use crate::review::view::bind_keys;

/// Everything a worktree changed since it left its base, kept up to date while someone works in it.
pub struct Review {
    folder: PathBuf,
    title: SharedString,
    base: String,
    content: Content,
    comments: Entity<Comments>,
    peek: Option<Peek>,
    /// The name under the pointer while Ctrl is down.
    link: Option<(DiffLinePosition, Range<usize>)>,
    /// The line under the pointer, with every name in it that leads somewhere.
    hovered_links: Option<(DiffLinePosition, Vec<Range<usize>>)>,
    current_change: Option<CurrentChange>,
    search: Option<Search>,
    /// Jumps to every new edit, until the reader takes over.
    is_following: bool,
    notice: Option<SharedString>,
    /// The reader tried to leave with a comment that is not saved.
    has_tried_to_leave: bool,
    history: History<Spot>,
    /// Null until the reader decides. Until then the width of the window does.
    shows_files: Option<bool>,
    focus: FocusHandle,
    /// So Page Down works right after opening a group.
    wants_focus_on_code: bool,
    regrouping: Option<Task<()>>,
    finding_origin: Option<Task<()>>,
    /// How much of the window is below the last click, to see whether something fits there.
    room_below_click: Pixels,
    _arrangements: Option<Task<()>>,
    _updates: Task<()>,
}

pub struct ReviewClosed;

impl EventEmitter<ReviewClosed> for Review {}

/// The worktree to show.
pub struct Opened {
    folder: PathBuf,
    base: String,
    pub title: SharedString,
    pub place: Option<ShownPlace>,
}

/// A file to go to, and a line in it.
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
}

impl From<&Worktree> for Opened {
    fn from(worktree: &Worktree) -> Self {
        Self {
            folder: worktree.path.clone(),
            base: worktree.base.clone(),
            title: t!(
                "review.title",
                repository = worktree.repository,
                name = worktree_name(worktree)
            )
            .to_string()
            .into(),
            place: None,
        }
    }
}

impl Review {
    pub fn open(opened: Opened, cx: &mut Context<Self>) -> Self {
        let Opened {
            folder,
            base,
            title,
            place,
        } = opened;
        let opened_folder = folder.clone();
        let compared_with = base.clone();
        let updates = cx.spawn(async move |review, cx| {
            let first_base = compared_with.clone();
            let first_look = cx
                .background_spawn(async move { look_first(&folder, &first_base) })
                .await;
            let started = review.update(cx, |review, cx| {
                let started = review.start(first_look, cx);
                review.show_place(place, cx);
                started
            });
            let Ok(Some(watched)) = started else {
                return;
            };
            while let Ok(event) = watched.events.recv().await {
                let WatchEvent::Edited(paths) = event else {
                    let _ = review.update(cx, |review, cx| {
                        review.notice = Some(t!("review.gone").to_string().into());
                        cx.notify();
                    });
                    return;
                };
                let source = watched.source.clone();
                let latest = cx
                    .background_spawn(async move { source.look_again(&paths) })
                    .await;
                let updated = review.update(cx, |review, cx| review.take_over(latest, cx));
                if updated.is_err() {
                    return;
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
            review.has_tried_to_leave &= review.is_writing(cx);
            cx.notify();
        })
        .detach();
        Self {
            folder: opened_folder,
            title,
            base,
            content: Content::Message(t!("review.loading").to_string().into()),
            comments,
            peek: None,
            link: None,
            hovered_links: None,
            current_change: None,
            search: None,
            is_following: false,
            notice: None,
            has_tried_to_leave: false,
            history: History::default(),
            shows_files: None,
            focus: cx.focus_handle(),
            wants_focus_on_code: false,
            regrouping: None,
            finding_origin: None,
            room_below_click: Pixels::ZERO,
            _arrangements: None,
            _updates: updates,
        }
    }

    pub fn shows(&self, opened: &Opened) -> bool {
        self.folder == opened.folder && self.base == opened.base
    }

    /// Goes back to the inbox, but never with a comment that isn't saved.
    fn leave(&mut self, cx: &mut Context<Self>) {
        if self.is_writing(cx) {
            self.ask_to_save(cx);
        } else {
            cx.emit(ReviewClosed);
        }
    }

    pub fn ask_to_save(&mut self, cx: &mut Context<Self>) {
        self.has_tried_to_leave = true;
        cx.notify();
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
        };
        let files = shown.clone();
        let refresh_time = Duration::from_millis(look.settings.refresh_milliseconds);
        self.comments.update(cx, |comments, cx| {
            comments.connect(saved_in, files, refresh_time, cx);
        });
        let diff = cx.new(|cx| new_diff(shown, &look.settings, cx));
        Self::listen_to(&diff, cx);
        let side_panel = cx.new(|_| SidePanel::new(look.source.root.clone()));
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
        self.follow_arrangements(cx);
        match look.watch {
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

    fn take_over(&mut self, latest: Result<LatestLook, ReviewError>, cx: &mut Context<Self>) {
        let Content::Changes(live) = &mut self.content else {
            return;
        };
        cx.notify();
        let edits = match latest.and_then(|latest| live.take_over(latest)) {
            Ok(edits) => edits,
            // What is on screen stays; the next edit tries again.
            Err(error) => {
                self.notice = Some(error.text().into());
                return;
            }
        };
        self.notice = None;
        let edited: HashSet<String> = edits.iter().map(|edit| edit.path.clone()).collect();
        if let Some(peek) = &mut self.peek {
            peek.content.refresh(&live.root, cx);
        }
        if edits.is_empty() {
            live.list_changes(cx);
            // A merge can change what uses what.
            self.regroup(cx);
            return;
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
        let saved = SettingsFile::find().and_then(|file| file.set_side_by_side(is_on));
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
        self.pause_following(cx);
        cx.notify();
    }
}
