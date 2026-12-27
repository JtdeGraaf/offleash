//! The rows of the inbox.

use std::time::{Duration, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, relative,
};
use offleash_core::comments::CommentCounts;
use offleash_core::inbox::{Entry, Worktree};
use offleash_core::pull_requests::PullRequest;
use offleash_core::reviewed::Progress;
use rust_i18n::t;

use crate::inbox::{Found, Inbox, ReviewSoFar, WorktreeOpened, ticket_text, worktree_name};
use crate::pull_request::{pull_request_color, pull_request_text};
use crate::session::{show_status, status_hint};
use crate::time::text_for_age;

impl Inbox {
    pub(super) fn show_entry(
        &self,
        entry: &Entry,
        found: &Found,
        now: SystemTime,
        has_room: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ticket = ticket_text(entry);
        let rows = entry.worktrees.iter().map(|worktree| {
            let pull_request = self.pull_request_of(worktree, found);
            show_worktree(
                worktree,
                found.review_of(worktree),
                pull_request,
                now,
                has_room,
                cx,
            )
        });
        div()
            .flex()
            .flex_none()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().w_24().flex_none().pt_1().child(Label::new(ticket)))
            .child(div().flex().flex_col().flex_1().min_w_0().children(rows))
            .into_any_element()
    }
}

fn show_worktree(
    worktree: &Worktree,
    review: Option<&ReviewSoFar>,
    pull_request: Option<&PullRequest>,
    now: SystemTime,
    has_room: bool,
    cx: &Context<Inbox>,
) -> AnyElement {
    let opened = worktree.clone();
    let session = review.and_then(|review| review.session.as_ref());
    let status_button = session.filter(|_| has_room).and_then(|session| {
        let opened = session.clone();
        let open = cx.listener(move |inbox, _, _, cx| {
            if let Some(Ok(found)) = &inbox.found {
                cx.open_url(&opened.link(&found.settings.session_link));
            }
        });
        let id = SharedString::from(format!("session {}", worktree.path.display()));
        let is_someone_elses = review.is_some_and(|review| review.is_someone_elses);
        let hint = status_hint(session.status, is_someone_elses);
        Some(show_status(id, session.status?, &hint, cx, open))
    });
    let quiet = cx.theme().muted_foreground;
    let row = div()
        .flex()
        .w_full()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .gap_3()
                .child(div().min_w_0().truncate().child(worktree_name(worktree)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(quiet)
                        .children(session.and_then(|session| session.name.clone())),
                )
                .children(status_button),
        )
        .children(review.and_then(|review| show_comment_counts(review.comments, cx)))
        .child(
            div()
                .w(relative(0.13))
                .truncate()
                .children(pull_request.map(|pull_request| {
                    div()
                        .text_color(pull_request_color(pull_request.status, cx))
                        .child(pull_request_text(pull_request))
                })),
        )
        .child(
            div().w_32().flex_none().text_color(quiet).child(
                review
                    .and_then(|review| text_for_progress(review, worktree))
                    .unwrap_or_default(),
            ),
        )
        .children(has_room.then(|| {
            div()
                .w(relative(0.13))
                .truncate()
                .text_color(quiet)
                .child(worktree.repository.clone())
        }))
        .child(
            div()
                .w_24()
                .flex_none()
                .text_color(quiet)
                .child(text_for_age(worktree.last_change, now)),
        );
    Button::new(SharedString::from(worktree.path.display().to_string()))
        .ghost()
        .small()
        .w_full()
        .accessibility_label(worktree_name(worktree))
        .child(row)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(WorktreeOpened(opened.clone()))))
        .into_any_element()
}

/// What the user can do something about comes first.
fn show_comment_counts(counts: CommentCounts, cx: &Context<Inbox>) -> Option<impl IntoElement> {
    let (text, color) = if counts.needs_user > 0 {
        let text = t!("inbox.needs_user", count = counts.needs_user);
        (text, cx.theme().warning)
    } else if counts.answered > 0 {
        let text = t!("inbox.answered", count = counts.answered);
        (text, cx.theme().success)
    } else if counts.held > 0 {
        let text = t!("inbox.held", count = counts.held);
        (text, cx.theme().foreground)
    } else if counts.waiting > 0 {
        let text = t!("inbox.waiting", count = counts.waiting);
        (text, cx.theme().muted_foreground)
    } else {
        return None;
    };
    Some(div().flex_none().text_color(color).child(text.to_string()))
}

/// Null for a worktree without changes, or one that was never on screen.
fn text_for_progress(review: &ReviewSoFar, worktree: &Worktree) -> Option<SharedString> {
    let (Progress { reviewed, files }, seen_at) = review.progress?;
    if files == 0 {
        return None;
    }
    // It is saved in whole seconds.
    let seen_until = seen_at + Duration::from_secs(1);
    let text = if worktree
        .last_change
        .is_some_and(|change| change > seen_until)
    {
        t!("inbox.changed")
    } else if reviewed == files {
        t!("inbox.reviewed")
    } else {
        t!("inbox.progress", reviewed = reviewed, count = files)
    };
    Some(text.to_string().into())
}
