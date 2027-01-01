//! To the next review with something to do for the user.

use gpui_kit::Context;
use offleash_core::next_review::find_next_review;
use offleash_core::pull_requests::has_newest_code;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::review::{Opened, Review};
use crate::shell::Shell;

impl Shell {
    pub(super) fn show_next_for_user(&mut self, cx: &mut Context<Self>) {
        let shown = self.tabs.shown().map(|shown| &self.tabs.reviews()[shown]);
        let review = shown.map(|open| open.review.clone());
        // Everything in this review first, so nobody has to come back for the rest.
        if review.is_some_and(|review| review.update(cx, Review::go_to_next_answer)) {
            return;
        }
        let current = shown.map(|open| open.from.folder.clone());
        let data_folder = self.data_folder.clone();
        let finding = run_in_background(cx, move || {
            find_next_review(&data_folder, current.as_deref())
        });
        cx.spawn(async move |shell, cx| {
            let found = finding.await;
            // The window can be closed in the meantime.
            let _ = shell.update(cx, |shell, cx| match found {
                Ok(Some(next)) => {
                    let opened = Opened::from(&next.worktree);
                    shell.open_asked(&next.worktree, opened, false, false, cx);
                    shell.go_to_comment(next.comment, cx);
                }
                Ok(None) => shell.show_next_pull_request(cx),
                Err(error) => {
                    let reason = error.text();
                    shell.tell(t!("window.not_shown", reason = reason).to_string(), cx);
                }
            });
        })
        .detach();
    }

    /// The list shows how far it is, and why when its code can't be read.
    fn show_next_pull_request(&mut self, cx: &mut Context<Self>) {
        let list = self.inbox.read(cx).pull_requests().clone();
        let to_review = list.read(cx).list_to_review();
        let finding = run_in_background(cx, move || {
            let mut to_review = to_review.into_iter();
            to_review.find(|(repository, one)| !has_newest_code(repository, one))
        });
        cx.spawn(async move |shell, cx| {
            let found = finding.await;
            // The window can be closed in the meantime.
            let _ = shell.update(cx, |shell, cx| match found {
                Some((repository, pull_request)) => {
                    shell.show_inbox(cx);
                    let inbox = shell.inbox.clone();
                    inbox.update(cx, |inbox, cx| inbox.choose_pull_requests(cx));
                    list.update(cx, |list, cx| list.open(repository, pull_request, cx));
                }
                None => shell.start_again(cx),
            });
        })
        .detach();
    }

    fn start_again(&mut self, cx: &mut Context<Self>) {
        let shown = self.tabs.shown().map(|shown| &self.tabs.reviews()[shown]);
        let review = shown.map(|open| open.review.clone());
        if !review.is_some_and(|review| review.update(cx, Review::go_to_first_answer)) {
            self.tell(t!("window.nobody_waits").to_string(), cx);
        }
    }

    fn go_to_comment(&self, comment: Option<i64>, cx: &mut Context<Self>) {
        if let (Some(shown), Some(id)) = (self.tabs.shown(), comment) {
            let review = &self.tabs.reviews()[shown].review;
            review.update(cx, |review, cx| review.go_to_comment(id, cx));
        }
    }

    fn tell(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        cx.notify();
    }
}
