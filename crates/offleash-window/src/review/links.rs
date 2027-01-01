//! The AI session that opened a review.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{Context, Task};
use offleash_core::comments::WorktreeKey;
use offleash_core::sessions::{LinkedSession, Sessions};
use offleash_core::settings::SettingsFile;

use crate::background::{BackgroundStore, run_in_background};
use crate::review::Review;

/// How often to see whether the session is still there.
const PAUSE_BETWEEN_CHECKS: Duration = Duration::from_secs(10);

pub(super) struct Links {
    pub(super) session: Option<LinkedSession>,
    _updates: Task<()>,
}

impl Links {
    /// Reads it now, and again for as long as the review is open. The review itself tells about settings with a mistake.
    pub(super) fn keep_reading(
        data_folder: &Arc<Path>,
        folder: PathBuf,
        cx: &mut Context<Review>,
    ) -> Self {
        Self {
            session: None,
            _updates: keep_reading_session(data_folder.clone(), folder, cx),
        }
    }
}

fn keep_reading_session(
    data_folder: Arc<Path>,
    folder: PathBuf,
    cx: &mut Context<Review>,
) -> Task<()> {
    cx.spawn(async move |review, cx| {
        let opened = run_in_background(cx, move || {
            let settings = SettingsFile::in_folder(&data_folder).read().ok()?;
            let sessions = Sessions::open(&data_folder).ok()?;
            let pause = Duration::from_millis(settings.refresh_milliseconds);
            Some((WorktreeKey::find(&folder)?, sessions, pause))
        });
        let Some((worktree, sessions, pause)) = opened.await else {
            return;
        };
        let sessions = cx.update(|cx| BackgroundStore::new(sessions, cx));
        let mut known_version = None;
        let mut checked_at = Instant::now();
        loop {
            let worktree = worktree.clone();
            let is_due = checked_at.elapsed() > PAUSE_BETWEEN_CHECKS;
            let read = sessions.run(move |sessions| {
                // A database that is busy for a moment gets another try.
                let version = sessions.version().ok();
                let has_to_read = version != known_version || is_due;
                let session = has_to_read.then(|| sessions.session_of(&worktree).ok());
                Some((version, session.flatten()?))
            });
            if let Some((version, session)) = read.await {
                known_version = version;
                checked_at = Instant::now();
                let shown = review.update(cx, |review, cx| {
                    if review.links.session != session {
                        review.links.session = session;
                        review.tell_comments_about_session(cx);
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
            cx.background_executor().timer(pause).await;
        }
    })
}

impl Review {
    /// Each comment says whether that session will see it.
    pub(super) fn tell_comments_about_session(&self, cx: &mut Context<Self>) {
        let status = self.session().and_then(|session| session.status);
        if let Some(loaded) = self.loaded() {
            let comments = loaded.read(cx).comments().clone();
            comments.update(cx, |comments, cx| comments.show_session(status, cx));
        }
    }
}
