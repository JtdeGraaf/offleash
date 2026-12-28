//! The page with only what is new since the user sent comments, so a fix is quick to check.

use std::collections::HashMap;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::DiffFile;
use gpui_kit::component::{Selectable as _, Sizable as _};
use gpui_kit::{AppContext as _, Context, Styled as _};
use offleash_core::changes::FileChange;
use offleash_core::commented::CommentedChanges;
use offleash_core::reviewed::ReviewState;
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::review::groups::Page;
use crate::review::live::{LiveChanges, OnlyNew, new_diff, scroll_to_top};
use crate::review::loaded::LoadedReview;

#[derive(Default)]
pub(super) struct SinceComments {
    /// Null when no comment was sent yet.
    pub(super) commented: Option<CommentedChanges>,
    /// From a comment that was sent while the page was open. It counts after that, so nothing disappears while the
    /// reader is still busy with it.
    later: Option<CommentedChanges>,
    /// By path.
    files: HashMap<String, OnlyNew>,
}

impl SinceComments {
    pub(super) fn new(commented: Option<CommentedChanges>) -> Self {
        Self {
            commented,
            ..Self::default()
        }
    }
}

impl LiveChanges {
    pub(super) fn find_since_comments(&mut self) {
        let Some(commented) = &self.since_comments.commented else {
            return;
        };
        let lines_around = self.settings.hidden_lines_around_change;
        let changes = self.changes.files().iter();
        let new = changes.filter_map(|change| {
            let change = commented.since(change, lines_around)?;
            OnlyNew::read(change, self.settings.hide_spaces)
        });
        self.since_comments.files = new.map(|new| (new.change.path.clone(), new)).collect();
    }

    pub(super) fn change_since_comments(&self, path: &str) -> Option<&FileChange> {
        let new = self.since_comments.files.get(path)?;
        Some(&new.change)
    }

    /// Whether the page shows only a part of a file that was never reviewed.
    pub(super) fn hides_unseen_code(&self, path: &str) -> bool {
        let is_here = matches!(self.page, Page::SinceComments(_));
        let shown = self.change_since_comments(path).filter(|_| is_here);
        let (Some(shown), Some(change)) = (shown, self.find_change(path)) else {
            return false;
        };
        shown.patch != change.patch && self.reviewed.state_of(change) == ReviewState::ToReview
    }

    /// In the order of the changes.
    pub(super) fn files_since_comments(&self) -> Vec<DiffFile> {
        let changes = self.changes.files().iter();
        changes
            .filter_map(|change| self.since_comments.files.get(&change.path))
            .map(|new| new.file.clone())
            .collect()
    }
}

impl LoadedReview {
    /// The changes are what the comments are about, so what comes after them is new.
    pub(super) fn remember_commented(&mut self, cx: &mut Context<Self>) {
        let live = &mut self.live;
        let mut commented = CommentedChanges::new(live.changes.files());
        // On that page the user sees all of it.
        if let Some(earlier) = &live.since_comments.commented
            && !matches!(live.page, Page::SinceComments(_))
        {
            let unread = live.since_comments.files.keys().filter(|path| {
                let change = live.find_change(path);
                change.is_some_and(|change| live.reviewed.state_of(change) != ReviewState::Reviewed)
            });
            for path in unread {
                commented.keep(earlier, path);
            }
        }
        if matches!(live.page, Page::SinceComments(_)) {
            live.since_comments.later = Some(commented.clone());
        } else {
            live.since_comments.commented = Some(commented.clone());
            live.find_since_comments();
        }
        let saving = self.commented.run(move |store| store.save(&commented));
        cx.spawn(async move |review, cx| {
            if let Err(error) = saving.await {
                let text = t!("review.not_remembered", reason = error.text()).to_string();
                let _ = review.update(cx, |review, cx| review.notify_about(text, cx));
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn leave_since_comments(&mut self) {
        let since = &mut self.live.since_comments;
        if let Some(later) = since.later.take() {
            since.commented = Some(later);
            self.live.find_since_comments();
        }
    }

    pub(super) fn show_since_comments(&mut self, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        self.open_since_comments(cx);
    }

    /// Without a place to come back to, for going back itself.
    pub(super) fn open_since_comments(&mut self, cx: &mut Context<Self>) {
        let live = &self.live;
        let files = live.files_since_comments();
        let settings = live.settings.clone();
        let diff = cx.new(|cx| new_diff(files, &settings, cx));
        Self::listen_to(&diff, cx);
        self.show_page(Page::SinceComments(diff.clone()), cx);
        self.live.count_change();
        scroll_to_top(&diff, cx);
    }

    /// Null when nothing is new, unless it is what the page shows.
    pub(super) fn show_since_comments_choice(&self, cx: &Context<Self>) -> Option<Button> {
        let count = self.live.since_comments.files.len();
        let is_shown = matches!(self.live.page, Page::SinceComments(_));
        (count > 0 || is_shown).then(|| {
            Button::new("since-comments")
                .ghost()
                .small()
                .flex_none()
                .label(t!("review.since_comments", count = count).to_string())
                .tooltip(t!("review.since_comments_hint").to_string())
                .selected(is_shown)
                .on_click(cx.listener(move |review, _, _, cx| {
                    if is_shown {
                        review.show_overview(cx);
                    } else {
                        review.show_since_comments(cx);
                    }
                }))
        })
    }
}
