//! Works out the groups again, after an edit or when an AI tool arranged them.

use std::time::Duration;

use gpui_kit::{AppContext as _, Context, Task};
use offleash_core::groups::GroupKind;
use offleash_core::look::GroupedChanges;
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;

impl LiveChanges {
    /// Whether there is a choice between the groups of an AI tool and our own.
    pub(super) fn has_arranged_groups(&self) -> bool {
        let mut groups = self.groups.iter();
        self.shows_own_groups || groups.any(|group| group.kind == GroupKind::Arranged)
    }
}

impl LoadedReview {
    /// Happens in the background, once at a time: each one keeps the whole index in memory.
    pub(super) fn regroup(&mut self, cx: &mut Context<Self>) {
        if self.regrouping.is_some() {
            self.is_regrouping_late = true;
            return;
        }
        let live = &self.live;
        let (source, index) = (live.source.clone(), live.index.clone());
        let changes = live.changes.files().to_vec();
        let arranged = if live.shows_own_groups {
            Vec::new()
        } else {
            live.arranged.clone()
        };
        self.regrouping = Some(cx.spawn(async move |review, cx| {
            let grouped = cx
                .background_spawn(async move { source.group(&index, &changes, &arranged) })
                .await;
            let _ = review.update(cx, |review, cx| {
                review.regrouping = None;
                if std::mem::take(&mut review.is_regrouping_late) {
                    review.regroup(cx);
                } else {
                    review.take_over_groups(grouped, cx);
                }
            });
        }));
    }

    fn take_over_groups(&mut self, grouped: GroupedChanges, cx: &mut Context<Self>) {
        let commented = self
            .comments
            .read(cx)
            .draft_line()
            .map(|line| line.path().clone());
        self.live.replace_groups(grouped, commented, cx);
        cx.notify();
    }

    /// Shows what an AI tool arranges while the review is open.
    pub(super) fn follow_arrangements(refresh_time: Duration, cx: &mut Context<Self>) -> Task<()> {
        let mut known_version = None;
        cx.spawn(async move |review, cx| {
            loop {
                cx.background_executor().timer(refresh_time).await;
                let updated = review.update(cx, |review, cx| {
                    let version = review.live.arrangements.version().ok();
                    if version != known_version {
                        known_version = version;
                        review.read_arrangement(cx);
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
        })
    }

    fn read_arrangement(&mut self, cx: &mut Context<Self>) {
        let live = &mut self.live;
        match live.arrangements.read(&live.worktree) {
            Ok(arranged) if arranged == live.arranged => {}
            Ok(arranged) => {
                live.arranged = arranged;
                live.shows_own_groups = false;
                self.regroup(cx);
            }
            // The groups on screen stay.
            Err(error) => {
                let text = t!("review.groups_not_read", reason = error.text()).to_string();
                self.notice = Some(text.into());
                cx.notify();
            }
        }
    }

    pub(super) fn toggle_own_groups(&mut self, cx: &mut Context<Self>) {
        self.live.shows_own_groups = !self.live.shows_own_groups;
        self.regroup(cx);
    }
}
