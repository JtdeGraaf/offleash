//! What git's history tells about the changes: where a line comes from, and which files usually change along.

use std::time::SystemTime;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{DiffLinePosition, DiffLineRange, DiffSide};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};
use offleash_core::changes::FileChange;
use offleash_core::comments::Side;
use offleash_core::companions::MissingFile;
use offleash_core::origin::{Commit, LineOrigin, find_line_origin};
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::peek::{Peek, PeekContent};
use crate::review::groups::Page;
use crate::review::live::LiveChanges;
use crate::review::{Content, Review};
use crate::time::text_for_age;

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
    /// Shows under a line which commit it comes from, or hides it again. Several lines are selected to copy or to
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
        self.finding_origin = Some(cx.spawn(async move |review, cx| {
            let origin = cx
                .background_spawn(async move {
                    find_line_origin(&root, &base, &found.change, found.side, found.line)
                })
                .await;
            let content = match origin {
                Ok(LineOrigin::Commit(commit)) => PeekContent::Commit(Box::new(commit)),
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
                PeekContent::Commit(_) | PeekContent::Message(_)
            )
        })
    }
}

pub(super) fn show_commit(commit: &Commit, cx: &App) -> AnyElement {
    let quiet = cx.theme().muted_foreground;
    let age = text_for_age(Some(commit.written_at), SystemTime::now());
    let details = t!(
        "origin.details",
        author = commit.author,
        age = age,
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
        .min_w_0()
        .child(SharedString::from(&commit.title))
        .child(line(details.to_string()))
        .children(other_path.map(line))
        .children(explanation)
        .into_any_element()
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
