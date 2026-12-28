//! To the next review with something to do for the user.

use gpui_kit::Context;
use offleash_core::next_review::find_next_review;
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
                Ok(None) => shell.start_again(cx),
                Err(error) => {
                    let reason = error.text();
                    shell.tell(t!("window.not_shown", reason = reason).to_string(), cx);
                }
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
