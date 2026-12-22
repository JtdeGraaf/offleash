mod groups;
mod live;
mod navigation;
mod overview;
mod view;

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::diff::{DiffEvent, DiffLinePosition, DiffSide};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, SharedString, Task,
};
use offleash_core::changes::FileChange;
use offleash_core::inbox::Worktree;
use offleash_core::index::Index;
use offleash_core::reviewed::ReviewState;
use offleash_core::settings::SettingsFile;
use offleash_core::watch::WatchEvent;
use offleash_core::window::WindowRequest;
use rust_i18n::t;

use crate::comments::{Comments, SavedIn};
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
    /// Jumps to every new edit, until the reader takes over.
    is_following: bool,
    notice: Option<SharedString>,
    /// The reader tried to leave with a comment that is not saved.
    has_tried_to_leave: bool,
    history: History<Spot>,
    /// Null until the reader decides. Until then the width of the window does.
    shows_files: Option<bool>,
    focus: FocusHandle,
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

/// What the groups are worked out from after an edit.
struct Updated {
    edited: HashSet<String>,
    index: Arc<Index>,
    changes: Vec<FileChange>,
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
                let Ok(updated) = updated else {
                    return;
                };
                let Some(Updated {
                    edited,
                    index,
                    changes,
                }) = updated
                else {
                    continue;
                };
                let source = watched.source.clone();
                let groups = cx
                    .background_spawn(async move { source.group(&index, &changes) })
                    .await;
                let regrouped = review.update(cx, |review, cx| {
                    if let Content::Changes(live) = &mut review.content {
                        live.replace_groups(groups, &edited, cx);
                        cx.notify();
                    }
                });
                if regrouped.is_err() {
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
            is_following: false,
            notice: None,
            has_tried_to_leave: false,
            history: History::default(),
            shows_files: None,
            focus: cx.focus_handle(),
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
            worktree: look.worktree,
            root: look.source.root.clone(),
        };
        let files = shown.clone();
        let refresh_time = Duration::from_millis(look.settings.refresh_milliseconds);
        self.comments.update(cx, |comments, cx| {
            comments.connect(saved_in, files, refresh_time, cx);
        });
        let diff = cx.new(|cx| new_diff(shown, &look.settings, cx));
        cx.subscribe(&diff, |review, _, event, cx| {
            if matches!(event, DiffEvent::Scrolled) {
                review.pause_following(cx);
            }
        })
        .detach();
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
            index: Arc::new(look.index),
            changes: look.changes,
            files: look.files,
            groups: look.groups,
            listed_groups: Rc::new([]),
            settings_changes: Vec::new(),
            page: Page::Overview,
            diff,
            side_panel,
            reviewed: look.reviewed,
            reviewed_paths: Default::default(),
            latest_edit: None,
            settings: look.settings,
        };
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

    /// Gives back what to group again. Also without an edit on screen, because a merge can change what uses what.
    fn take_over(
        &mut self,
        latest: Result<LatestLook, ReviewError>,
        cx: &mut Context<Self>,
    ) -> Option<Updated> {
        let Content::Changes(live) = &mut self.content else {
            return None;
        };
        cx.notify();
        let edits = match latest.and_then(|latest| live.take_over(latest)) {
            Ok(edits) => edits,
            // What is on screen stays; the next edit tries again.
            Err(error) => {
                self.notice = Some(error.text().into());
                return None;
            }
        };
        self.notice = None;
        // The line with the link may be another one now.
        if let Some(peek) = &mut self.peek
            && let Some(line) = &peek.under
            && edits.iter().any(|edit| *line.path() == edit.path)
        {
            peek.under = None;
        }
        let updated = Updated {
            edited: edits.iter().map(|edit| edit.path.clone()).collect(),
            index: live.index.clone(),
            changes: live.changes.files().to_vec(),
        };
        if edits.is_empty() {
            live.list_changes(cx);
            return Some(updated);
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
        let known: HashSet<SharedString> = live
            .diff
            .read(cx)
            .files()
            .iter()
            .map(|file| file.path().clone())
            .collect();
        let shown = in_order(&live.changes, &live.files);
        self.comments
            .update(cx, |comments, _| comments.follow_code(shown.clone()));
        let followed_edit = new_edit.clone().filter(|_| self.is_following);
        live.latest_edit = new_edit.or(live.latest_edit.take());
        let lines_above = live.settings.lines_above_edit;
        let place = live.diff.read(cx).top_visible_line(DiffSide::Modified);
        live.diff.update(cx, |diff, cx| diff.set_files(shown, cx));
        for change in live.changes.files() {
            // A generated file the reader unfolded stays that way.
            let is_new = !known.contains(change.path.as_str());
            if updated.edited.contains(&change.path) && (is_new || !change.is_generated) {
                live.fold(change, cx);
            }
        }
        // Folding moves the view, so this comes last.
        live.diff.update(cx, |diff, cx| {
            if let Some(edit) = followed_edit {
                jump_to_line(diff, &edit, lines_above, cx);
            } else if let Some(place) = place
                && !diff.is_file_collapsed(place.path())
            {
                diff.scroll_to_line(place, cx);
            }
        });
        live.list_changes(cx);
        self.link = None;
        Some(updated)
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
        for path in paths {
            let Some(change) = live.changes.files().iter().find(|one| one.path == *path) else {
                continue;
            };
            let result = if is_reviewed {
                live.reviewed.mark(change)
            } else {
                live.reviewed.unmark(path)
            };
            if let Err(error) = result {
                let text = t!("review.not_marked", reason = error.text()).to_string();
                self.notice = Some(text.into());
            }
            live.fold(change, cx);
        }
        live.list_changes(cx);
        self.pause_following(cx);
        cx.notify();
    }
}
