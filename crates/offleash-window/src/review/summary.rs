//! What a change is about in a few words: the summary of an AI tool, or else the titles of the commits.

use std::time::SystemTime;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::{Context, Div, ParentElement as _, Styled as _, div};
use offleash_core::commits::CommitTitles;
use offleash_core::summary::Summary;
use rust_i18n::t;

use crate::review::linked_text::show_linked_text;
use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;
use crate::sections::show_section;
use crate::time::text_for_age;

/// Null when there is nothing to tell.
pub(super) fn show_what_it_is_about(live: &LiveChanges, cx: &Context<LoadedReview>) -> Option<Div> {
    match &live.summary {
        Some(summary) => Some(show_summary(summary, live, cx)),
        None => show_commits(&live.commits, cx),
    }
}

fn show_summary(summary: &Summary, live: &LiveChanges, cx: &Context<LoadedReview>) -> Div {
    let age = text_for_age(Some(summary.written_at), SystemTime::now());
    let written = t!("summary.written", age = age).to_string();
    let newer = summary.count_newer(live.changes.files());
    let outdated = (newer > 0).then(|| {
        div()
            .text_color(cx.theme().warning)
            .child(t!("summary.outdated", count = newer).to_string())
    });
    show_section(t!("summary.title").to_string(), cx)
        .child(div().w_full().whitespace_normal().child(show_linked_text(
            "summary".into(),
            &live.summary_text,
            cx,
        )))
        .child(
            div()
                .flex()
                .gap_3()
                .pt_1()
                .text_color(cx.theme().muted_foreground)
                .child(written)
                .children(outdated),
        )
}

fn show_commits(commits: &CommitTitles, cx: &Context<LoadedReview>) -> Option<Div> {
    if commits.latest.is_empty() {
        return None;
    }
    let earlier = (commits.earlier > 0).then(|| {
        div()
            .text_color(cx.theme().muted_foreground)
            .child(t!("summary.earlier", count = commits.earlier).to_string())
    });
    let titles = commits.latest.iter();
    let titles = titles.map(|title| div().w_full().truncate().child(title.clone()));
    let section = show_section(t!("summary.commits").to_string(), cx);
    Some(section.children(earlier).children(titles))
}

impl LoadedReview {
    /// It is of no use to the user once there is a summary.
    pub(super) fn close_request_for_summary(&self, cx: &mut Context<Self>) {
        if self.live.summary.is_some() {
            let request = t!("summary.request").to_string();
            self.comments
                .update(cx, |comments, cx| comments.close_done(&request, cx));
        }
    }

    /// Null when no agent would write one, or when there is a good one.
    pub(super) fn show_ask_for_summary(
        &self,
        live: &LiveChanges,
        cx: &Context<Self>,
    ) -> Option<Button> {
        let comments = self.comments.read(cx);
        let request = t!("summary.request").to_string();
        // An agent never works on the pull request of someone else.
        let can_ask = self.is_live() && comments.pull_request().is_none();
        if !can_ask || comments.is_waiting_for(&request) {
            return None;
        }
        let label = match &live.summary {
            None => t!("summary.ask"),
            Some(summary) if summary.count_newer(live.changes.files()) > 0 => {
                t!("summary.ask_again")
            }
            Some(_) => return None,
        };
        let ask = cx.listener(move |review, _, _, cx| {
            let request = request.clone();
            review
                .comments
                .update(cx, |comments, cx| comments.send(request, None, cx));
        });
        Some(
            Button::new("ask-for-summary")
                .link()
                .small()
                .label(label.to_string())
                .on_click(ask),
        )
    }
}
