use std::collections::HashMap;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use async_channel::{Receiver, unbounded};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{
    Diff, DiffDecoration, DiffEvent, DiffFile, DiffLinePosition, DiffLineRange, DiffParseError,
    DiffSide, DiffSpanHighlight, DiffState, DiffTextPosition,
};
use gpui_kit::component::label::Label;
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, CursorStyle, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, transparent_black,
};
use offleash_core::changes::{Changes, Edit, FileChange, read_changes};
use offleash_core::comments::{CommentStore, WorktreeKey};
use offleash_core::database::DatabaseError;
use offleash_core::git::{GitError, find_worktree_root};
use offleash_core::inbox::Worktree;
use offleash_core::index::{Index, Place};
use offleash_core::language::Languages;
use offleash_core::settings::{SettingsError, SettingsFile, find_data_folder};
use offleash_core::watch::{WatchEvent, WorktreeWatch, watch_worktree};
use offleash_core::window::WindowRequest;
use rust_i18n::t;
use thiserror::Error;

use crate::comments::{Comments, SavedIn};
use crate::inbox::worktree_name;
use crate::peek::{Peek, position_of};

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

struct LiveChanges {
    root: PathBuf,
    index: Index,
    changes: Changes,
    /// Every changed file as the diff shows it, by path.
    files: HashMap<String, DiffFile>,
    diff: Entity<DiffState>,
    latest_edit: Option<DiffLinePosition>,
    lines_above_edit: usize,
}

struct FirstLook {
    root: PathBuf,
    index: Index,
    changes: Changes,
    files: HashMap<String, DiffFile>,
    lines_above_edit: usize,
    comments: CommentStore,
    comment_refresh: Duration,
    /// Null with the reason when new edits can't be noticed.
    watch: Result<(WorktreeWatch, Receiver<WatchEvent>), String>,
}

#[derive(Debug, Error)]
enum ReviewError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Comments(#[from] DatabaseError),
    #[error(transparent)]
    NotUnderstood(#[from] DiffParseError),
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
            let Ok(Some((root, _watch, events))) = started else {
                return;
            };
            while let Ok(event) = events.recv().await {
                if event == WatchEvent::Gone {
                    let _ = review.update(cx, |review, cx| {
                        review.notice = Some(t!("review.gone").to_string().into());
                        cx.notify();
                    });
                    return;
                }
                let (folder, base) = (root.clone(), compared_with.clone());
                let files = cx
                    .background_spawn(async move { read_changes(&folder, &base) })
                    .await;
                let updated = review.update(cx, |review, cx| review.take_over(files, cx));
                if updated.is_err() {
                    return;
                }
            }
        });

        let comments = cx.new(|_| Comments::default());
        cx.observe(&comments, |_, _, cx| cx.notify()).detach();
        Self {
            folder: opened_folder,
            title,
            base,
            content: Content::Message(t!("review.loading").to_string().into()),
            comments,
            peek: None,
            link: None,
            is_following: true,
            notice: None,
            _updates: updates,
        }
    }

    pub fn shows(&self, opened: &Opened) -> bool {
        self.folder == opened.folder && self.base == opened.base
    }

    pub fn is_writing(&self, cx: &App) -> bool {
        self.comments.read(cx).is_writing(cx)
    }

    /// Goes to a line, or to the changes in a file.
    pub fn show_place(&mut self, place: Option<ShownPlace>, cx: &mut Context<Self>) {
        let (Some(place), Content::Changes(live)) = (place, &self.content) else {
            return;
        };
        self.is_following = false;
        if place.line.is_none() && live.files.contains_key(&place.path) {
            live.diff
                .update(cx, |diff, cx| diff.scroll_to_file(&place.path, cx));
            self.peek = None;
            cx.notify();
            return;
        }
        let place = Place {
            path: place.path,
            line: place.line.unwrap_or(1),
        };
        self.go_to(&place, cx);
    }

    /// Gives back what is needed to wait for the next edits.
    fn start(
        &mut self,
        first_look: Result<FirstLook, ReviewError>,
        cx: &mut Context<Self>,
    ) -> Option<(PathBuf, WorktreeWatch, Receiver<WatchEvent>)> {
        cx.notify();
        let look = match first_look {
            Ok(look) => look,
            Err(error) => {
                self.content = Content::Message(error.text().into());
                return None;
            }
        };
        let shown = in_order(&look.changes, &look.files);
        if let Some(worktree) = WorktreeKey::find(&look.root) {
            let saved_in = SavedIn {
                store: look.comments,
                worktree,
                root: look.root.clone(),
            };
            let files = shown.clone();
            self.comments.update(cx, |comments, cx| {
                comments.connect(saved_in, files, look.comment_refresh, cx);
            });
        }
        let diff = cx.new(|cx| DiffState::new(shown, cx));
        cx.subscribe(&diff, |review, _, event, cx| {
            if matches!(event, DiffEvent::Scrolled) {
                review.pause_following(cx);
            }
        })
        .detach();
        self.content = Content::Changes(Box::new(LiveChanges {
            root: look.root.clone(),
            index: look.index,
            changes: look.changes,
            files: look.files,
            diff,
            latest_edit: None,
            lines_above_edit: look.lines_above_edit,
        }));
        match look.watch {
            Ok((watch, events)) => Some((look.root, watch, events)),
            Err(reason) => {
                self.notice = Some(t!("review.not_watched", reason = reason).to_string().into());
                None
            }
        }
    }

    fn take_over(&mut self, files: Result<Vec<FileChange>, GitError>, cx: &mut Context<Self>) {
        let Content::Changes(live) = &mut self.content else {
            return;
        };
        cx.notify();
        let result = files
            .map_err(ReviewError::from)
            .and_then(|files| Ok(live.update(files)?));
        let edits = match result {
            Ok(edits) => edits,
            // What is on screen stays; the next edit tries again.
            Err(error) => {
                self.notice = Some(error.text().into());
                return;
            }
        };
        self.notice = None;
        if edits.is_empty() {
            return;
        }

        live.latest_edit = edits.iter().find_map(|edit| {
            let line = edit.line?;
            Some(DiffLinePosition::new(
                edit.path.clone(),
                DiffSide::Modified,
                line,
            ))
        });
        let shown = in_order(&live.changes, &live.files);
        self.comments
            .update(cx, |comments, _| comments.follow_code(shown.clone()));
        let latest_edit = live.latest_edit.clone().filter(|_| self.is_following);
        let lines_above = live.lines_above_edit;
        live.diff.update(cx, |diff, cx| {
            let place = diff.top_visible_line(DiffSide::Modified);
            diff.set_files(shown, cx);
            if let Some(latest_edit) = latest_edit {
                jump_to_line(diff, &latest_edit, lines_above, cx);
            } else if let Some(place) = place {
                diff.scroll_to_line(place, cx);
            }
        });
        self.link = None;
    }

    fn pause_following(&mut self, cx: &mut Context<Self>) {
        if self.is_following {
            self.is_following = false;
            cx.notify();
        }
    }

    fn set_following(&mut self, is_following: bool, cx: &mut Context<Self>) {
        self.is_following = is_following;
        if let Content::Changes(live) = &self.content
            && let Some(latest_edit) = live.latest_edit.clone().filter(|_| is_following)
        {
            live.diff.update(cx, |diff, cx| {
                jump_to_line(diff, &latest_edit, live.lines_above_edit, cx);
            });
        }
        cx.notify();
    }

    fn point_at(&mut self, position: Option<&DiffTextPosition>, cx: &mut Context<Self>) {
        let link = position.and_then(|position| self.find_link(position));
        if self.link != link {
            self.link = link;
            cx.notify();
        }
    }

    fn find_link(&self, position: &DiffTextPosition) -> Option<(DiffLinePosition, Range<usize>)> {
        let line = position.position();
        // The index knows the code as it is now, not the removed lines.
        if line.side() != DiffSide::Modified {
            return None;
        }
        let Content::Changes(live) = &self.content else {
            return None;
        };
        let columns = live
            .index
            .find_link(line.path(), line.line(), position.offset())?;
        Some((line.clone(), columns))
    }

    fn follow_link(&mut self, position: &DiffTextPosition, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let line = position.position();
        let places = live
            .index
            .follow_link(line.path(), line.line(), position.offset());
        match places.as_slice() {
            [] => self.peek = Some(Peek::Message(t!("review.no_usages").to_string().into())),
            [place] => self.go_to(place, cx),
            _ => self.peek = Some(Peek::Choice(places)),
        }
        cx.notify();
    }

    fn go_to(&mut self, place: &Place, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let position = position_of(place);
        if live.diff.read(cx).has_line(&position) {
            let lines_above = live.lines_above_edit;
            live.diff.update(cx, |diff, cx| {
                jump_to_line(diff, &position, lines_above, cx);
            });
            self.peek = None;
        } else {
            self.peek = Some(Peek::at(&live.root, place, cx));
        }
        cx.notify();
    }

    fn show_code(&self, state: &Entity<DiffState>, cx: &Context<Self>) -> Diff {
        let review = cx.entity();
        let clicked_review = review.clone();
        let link = self.link.iter().map(|(line, columns)| {
            DiffSpanHighlight::new(line.clone(), columns.clone())
                .with_underline()
                .with_foreground(cx.theme().link)
                .with_background(transparent_black())
        });
        Diff::new(state)
            .size_full()
            .span_highlights(link)
            .when(self.link.is_some(), |diff| {
                diff.text_cursor(CursorStyle::PointingHand)
            })
            .on_text_hover(move |position, modifiers, _, cx| {
                let position = position.filter(|_| modifiers.secondary(cx));
                review.update(cx, |review, cx| review.point_at(position, cx));
            })
            .on_text_click(move |position, click, _, cx| {
                if !click.modifiers().secondary(cx) {
                    return false;
                }
                clicked_review.update(cx, |review, cx| review.follow_link(position, cx));
                true
            })
    }

    fn show_peek(&self, peek: &Peek, cx: &Context<Self>) -> AnyElement {
        let (title, body) = match peek {
            Peek::Message(text) => (text.clone(), div().into_any_element()),
            Peek::Choice(places) => (
                t!("review.places", count = places.len()).to_string().into(),
                show_choice(places, cx).into_any_element(),
            ),
            Peek::File(state) => {
                let path = state.read(cx).files()[0].path().clone();
                let code = self.show_code(state, cx).header_visible(false);
                (path, code.into_any_element())
            }
        };
        let close = Button::new("close-peek")
            .ghost()
            .small()
            .icon(IconName::Close)
            .accessibility_label(t!("review.close").to_string())
            .on_click(cx.listener(|review, _, _, cx| {
                review.peek = None;
                cx.notify();
            }));

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .bg(cx.theme().sidebar)
                    .child(Label::new(title))
                    .child(close),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

impl Review {
    fn show_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let back = Button::new("back")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .label(t!("review.back").to_string())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ReviewClosed)));
        let follow = Switch::new("follow")
            .small()
            .label(t!("review.follow").to_string())
            .checked(self.is_following)
            .on_click(cx.listener(|review, is_on, _, cx| review.set_following(*is_on, cx)));
        let since = t!("review.since", base = self.base).to_string();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_2()
            .py_1()
            .bg(cx.theme().sidebar)
            .child(back)
            .child(div().truncate().child(self.title.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(since),
            )
            .child(follow)
    }

    fn show_changes(&self, live: &LiveChanges, cx: &Context<Self>) -> AnyElement {
        if live.changes.files().is_empty() {
            let text = t!("review.empty", base = self.base).to_string();
            return show_message(text.into());
        }

        let latest_edit = live.latest_edit.iter().map(|line| {
            DiffDecoration::new(DiffLineRange::new(
                line.path().clone(),
                line.side(),
                line.line(),
                line.line(),
            ))
        });
        let diff = self.show_code(&live.diff, cx).decorations(latest_edit);
        let code = div()
            .size_full()
            // Any way of moving through the code means the reader takes over.
            .capture_any_mouse_down(cx.listener(|review, _, _, cx| review.pause_following(cx)))
            .capture_key_down(cx.listener(|review, _, _, cx| review.pause_following(cx)))
            .child(Comments::show_in(&self.comments, diff, &live.diff, cx));
        let panels = v_resizable("review").child(resizable_panel().child(code));
        match &self.peek {
            Some(peek) => panels
                .child(resizable_panel().child(self.show_peek(peek, cx)))
                .into_any_element(),
            None => panels.into_any_element(),
        }
    }
}

impl Render for Review {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problem = self.comments.read(cx).problem();
        let notices = self.notice.iter().chain(problem).map(|notice| {
            let text = Label::new(notice.clone()).text_color(cx.theme().warning);
            div().flex_none().px_3().py_1().child(text)
        });
        let body = match &self.content {
            Content::Message(text) => show_message(text.clone()),
            Content::Changes(live) => self.show_changes(live, cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.show_bar(cx))
            .children(notices)
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl LiveChanges {
    fn update(&mut self, files: Vec<FileChange>) -> Result<Vec<Edit>, DiffParseError> {
        let edits = self.changes.update(files, SystemTime::now());
        for edit in &edits {
            match fs::read(self.root.join(&edit.path)) {
                Ok(content) => self
                    .index
                    .update_file(&edit.path, &String::from_utf8_lossy(&content)),
                Err(_) => self.index.remove_file(&edit.path),
            }
            self.files.remove(&edit.path);
        }
        for change in self.changes.files() {
            if !self.files.contains_key(&change.path) {
                self.files
                    .insert(change.path.clone(), read_diff_file(change)?);
            }
        }
        Ok(edits)
    }
}

impl ReviewError {
    fn text(&self) -> String {
        match self {
            Self::Git(GitError::NotStarted(reason)) => {
                t!("review.git_not_started", reason = reason).to_string()
            }
            Self::Git(error) => t!("review.git_failed", reason = error).to_string(),
            Self::Settings(error) => error.to_string(),
            Self::Comments(error) => t!("comment.not_read", reason = error).to_string(),
            Self::NotUnderstood(error) => t!(
                "review.not_understood",
                line = error.line(),
                reason = error.message()
            )
            .to_string(),
        }
    }
}

fn show_message(text: SharedString) -> AnyElement {
    div()
        .flex()
        .size_full()
        .items_center()
        .justify_center()
        .child(Label::new(text))
        .into_any_element()
}

/// Shows some code above the line as well, as far as the diff has it.
fn jump_to_line(
    diff: &mut DiffState,
    line: &DiffLinePosition,
    lines_above: usize,
    cx: &mut Context<DiffState>,
) {
    let first_line = line.line().saturating_sub(lines_above).max(1);
    let top = (first_line..=line.line())
        .map(|number| DiffLinePosition::new(line.path().clone(), line.side(), number))
        .find(|position| diff.has_line(position));
    if let Some(top) = top {
        diff.scroll_to_line(top, cx);
    }
}

fn look_first(folder: &Path, base: &str) -> Result<FirstLook, ReviewError> {
    let settings = SettingsFile::find()?.read()?;
    let root = find_worktree_root(folder)?;
    // Watching starts before reading, so no edit falls in between.
    let (sender, events) = unbounded();
    let watch = watch_worktree(root.clone(), &settings.watch, move |event| {
        // Nobody listens any more once the review is closed.
        let _ = sender.try_send(event);
    })
    .map(|watch| (watch, events))
    .map_err(|error| error.to_string());

    let changes = Changes::new(read_changes(&root, base)?);
    let files = changes
        .files()
        .iter()
        .map(|change| Ok((change.path.clone(), read_diff_file(change)?)))
        .collect::<Result<_, DiffParseError>>()?;
    let languages = Languages::load().expect("the built-in language files are valid");
    let index = Index::of_repository(&root, languages)?;
    Ok(FirstLook {
        root,
        index,
        changes,
        files,
        lines_above_edit: settings.lines_above_edit,
        comments: CommentStore::open(&find_data_folder()?)?,
        comment_refresh: Duration::from_millis(settings.refresh_milliseconds),
        watch,
    })
}

fn read_diff_file(change: &FileChange) -> Result<DiffFile, DiffParseError> {
    let file = DiffFile::parse(&change.patch)?.into_iter().next();
    Ok(file.expect("a patch that can be read has a file in it"))
}

fn in_order(changes: &Changes, files: &HashMap<String, DiffFile>) -> Vec<DiffFile> {
    changes
        .files()
        .iter()
        .map(|change| files[&change.path].clone())
        .collect()
}

fn show_choice(places: &[Place], cx: &Context<Review>) -> impl IntoElement {
    let buttons = places.iter().enumerate().map(|(number, place)| {
        let chosen = place.clone();
        Button::new(number)
            .ghost()
            .small()
            .label(format!("{}:{}", place.path, place.line))
            .on_click(cx.listener(move |review, _, _, cx| review.go_to(&chosen, cx)))
    });
    div()
        .id("places")
        .flex()
        .flex_col()
        .items_start()
        .size_full()
        .p_2()
        .overflow_y_scroll()
        .children(buttons)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_every_kind_of_change_git_writes() {
        for (path, patch) in [
            (
                "empty.txt",
                "diff --git a/empty.txt b/empty.txt\nnew file mode 100644\n",
            ),
            (
                "logo.png",
                "diff --git a/logo.png b/logo.png\nnew file mode 100644\n\
                 Binary files /dev/null and b/logo.png differ\n",
            ),
            (
                "a new file.txt",
                "diff --git a/a new file.txt b/a new file.txt\nnew file mode 100644\n\
                 --- /dev/null\n+++ b/a new file.txt\n@@ -0,0 +1,1 @@\n+one\n",
            ),
            (
                "new name.txt",
                "diff --git a/old.txt b/new name.txt\nsimilarity index 100%\n\
                 rename from old.txt\nrename to new name.txt\n",
            ),
        ] {
            let change = FileChange {
                path: path.to_owned(),
                patch: patch.to_owned(),
                changed_at: None,
            };
            assert_eq!(read_diff_file(&change).unwrap().path().as_str(), path);
        }
    }
}
