//! What git's history tells about the changes: where a line comes from, and which files usually change along.

use std::time::SystemTime;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{DiffLinePosition, DiffLineRange, DiffSide};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px, rems,
};
use offleash_core::changes::FileChange;
use offleash_core::comments::Side;
use offleash_core::companions::MissingFile;
use offleash_core::origin::{Commit, LineOrigin, find_line_origin};
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::peek::{Peek, PeekContent, ShownCommits};
use crate::review::groups::Page;
use crate::review::live::LiveChanges;
use crate::review::{Content, Review};
use crate::time::text_for_age;

/// The message and the list of commits go below each other when they can't both have this.
const MESSAGE_WIDTH_REMS: f32 = 20.;

/// A line as git knows it.
struct LineInGit {
    change: FileChange,
    side: Side,
    line: usize,
}

impl LiveChanges {
    /// Null for a line that was removed since the last review. That one was never in the base.
    fn find_in_git(&self, position: &DiffLinePosition) -> Option<LineInGit> {
        let change = self.find_change(position.path())?;
        let (side, line) = match position.side() {
            DiffSide::Modified => (Side::New, position.line()),
            DiffSide::Original => {
                let since = self.since_review_on_page(position.path());
                let shown = since.unwrap_or(change);
                match shown.new_line_of(position.line()) {
                    Some(line) => (Side::New, line),
                    None if since.is_some() => return None,
                    None => (Side::Old, position.line()),
                }
            }
        };
        Some(LineInGit {
            change: change.clone(),
            side,
            line,
        })
    }

    fn missing_on_page(&self) -> Vec<&MissingFile> {
        let Page::Group(shown) = &self.page else {
            return Vec::new();
        };
        let paths = &self.groups[shown.number].paths;
        let missing = self.missing.iter();
        missing
            .filter(|file| paths.contains(&file.companion))
            .collect()
    }
}

impl Review {
    /// Shows under a line which commits it comes from, or hides it again. Several lines are selected to copy or to
    /// comment on.
    pub(super) fn toggle_origin(&mut self, lines: &DiffLineRange, cx: &mut Context<Self>) {
        let is_one_line = lines.start() == lines.end() && lines.side() == lines.end_side();
        let clicked = DiffLinePosition::new(lines.path().clone(), lines.side(), lines.start());
        let Content::Changes(live) = &self.content else {
            return;
        };
        let found = live.find_in_git(&clicked);
        // An unchanged line has room under it on its new side.
        let line = match &found {
            Some(found) if found.side == Side::New => {
                DiffLinePosition::new(clicked.path().clone(), DiffSide::Modified, found.line)
            }
            _ => clicked,
        };
        let is_shown = self
            .shown_origin()
            .is_some_and(|peek| peek.under.as_ref() == Some(&line));
        self.finding_origin = None;
        if !is_one_line || is_shown {
            self.close_origin(cx);
            return;
        }
        let Some(found) = found else {
            let text = t!("origin.only_in_review").to_string();
            self.show_origin(PeekContent::Message(text.into()), line, cx);
            return;
        };
        let (root, base) = (live.root.clone(), self.base.clone());
        let version = self.version.clone();
        let most_commits = live.settings.history.most_line_commits;
        self.finding_origin = Some(cx.spawn(async move |review, cx| {
            let origin = cx
                .background_spawn(async move {
                    let LineInGit { change, side, line } = found;
                    find_line_origin(&root, &version, &base, &change, side, line, most_commits)
                })
                .await;
            let content = match origin {
                Ok(LineOrigin::Committed(history)) => {
                    PeekContent::Commits(ShownCommits { history, opened: 0 })
                }
                Ok(LineOrigin::NotCommitted) => {
                    PeekContent::Message(t!("origin.not_committed").to_string().into())
                }
                Err(error) => PeekContent::Message(error.text().into()),
            };
            let _ = review.update(cx, |review, cx| review.show_origin(content, line, cx));
        }));
    }

    fn show_origin(
        &mut self,
        content: PeekContent,
        line: DiffLinePosition,
        cx: &mut Context<Self>,
    ) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let needed = px(live.settings.opened_commit_height as f32);
        self.peek = Some(Peek {
            content,
            under: Some(line.clone()),
        });
        self.make_room(&line, self.room_below_click, needed, cx);
        cx.notify();
    }

    fn open_commit(&mut self, number: usize, cx: &mut Context<Self>) {
        if let Some(Peek {
            content: PeekContent::Commits(shown),
            ..
        }) = &mut self.peek
        {
            shown.opened = number;
            cx.notify();
        }
    }

    fn close_origin(&mut self, cx: &mut Context<Self>) {
        if self.shown_origin().is_some() {
            self.peek = None;
            cx.notify();
        }
    }

    fn shown_origin(&self) -> Option<&Peek> {
        self.peek.as_ref().filter(|peek| {
            matches!(
                peek.content,
                PeekContent::Commits(_) | PeekContent::Message(_)
            )
        })
    }
}

/// The opened commit, and beside it all commits of the line to choose from.
pub(super) fn show_commits(shown: &ShownCommits, cx: &Context<Review>) -> AnyElement {
    let commits = &shown.history.commits;
    let list = (commits.len() > 1).then(|| show_commit_list(shown, cx));
    div()
        .flex()
        .flex_wrap()
        .gap_4()
        .child(show_commit(&commits[shown.opened], cx))
        .children(list)
        .into_any_element()
}

fn show_commit(commit: &Commit, cx: &App) -> impl IntoElement {
    let quiet = cx.theme().muted_foreground;
    let details = t!(
        "origin.details",
        author = commit.author,
        age = age_of(commit),
        id = commit.id
    );
    let other_path = commit
        .other_path
        .as_ref()
        .map(|path| t!("origin.other_path", path = path).to_string());
    let line = |text: String| div().text_color(quiet).child(text);
    let explanation = (!commit.explanation.is_empty())
        .then(|| div().pt_1().child(SharedString::from(&commit.explanation)));
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(rems(MESSAGE_WIDTH_REMS))
        .child(SharedString::from(&commit.title))
        .child(line(details.to_string()))
        .children(other_path.map(line))
        .children(explanation)
}

fn show_commit_list(shown: &ShownCommits, cx: &Context<Review>) -> impl IntoElement {
    let theme = cx.theme();
    let quiet = theme.muted_foreground;
    let (active, hovered) = (theme.accent, theme.list_hover);
    let history = &shown.history;
    let rows = history.commits.iter().enumerate().map(|(number, commit)| {
        div()
            .id(number)
            .flex()
            .gap_2()
            .px_2()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(|row| row.bg(hovered))
            .when(number == shown.opened, |row| row.bg(active))
            .on_click(cx.listener(move |review, _, _, cx| review.open_commit(number, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(&commit.title)),
            )
            .child(div().flex_none().text_color(quiet).child(age_of(commit)))
    });
    let count = history.commits.len();
    let more = history
        .has_more
        .then(|| t!("origin.more", count = count).to_string());
    let line = |text: String| div().px_2().text_color(quiet).child(text);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(rems(MESSAGE_WIDTH_REMS))
        .child(line(t!("origin.all").to_string()))
        .children(rows)
        .children(more.map(line))
}

fn age_of(commit: &Commit) -> SharedString {
    text_for_age(Some(commit.written_at), SystemTime::now())
}

/// Files that usually change together with one in the group on screen, but are the same as before.
pub(super) fn show_missing(live: &LiveChanges, cx: &Context<Review>) -> Option<impl IntoElement> {
    let missing = live.missing_on_page();
    if missing.is_empty() {
        return None;
    }
    let links = missing.into_iter().map(|file| {
        let path = file.path.clone();
        let reason = t!(
            "group.missing_reason",
            path = file.path,
            times = file.times_together,
            count = file.times_changed,
            companion = name_of(&file.companion)
        );
        Button::new(SharedString::from(format!("missing {path}")))
            .link()
            .small()
            .label(name_of(&path).to_owned())
            .tooltip(reason.to_string())
            .on_click(cx.listener(move |review, _, _, cx| review.open_file(&path, cx)))
    });
    Some(
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .w_full()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(t!("group.missing").to_string())
            .children(links),
    )
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
