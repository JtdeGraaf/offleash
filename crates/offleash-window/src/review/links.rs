//! What a review is connected to outside the code: the AI session that opened it, and its pull request.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::{Context, IntoElement, ParentElement as _, Styled as _, Task, div};
use offleash_core::comments::WorktreeKey;
use offleash_core::pull_requests::{PullRequest, read_pull_request};
use offleash_core::sessions::{LinkedSession, Sessions};
use offleash_core::settings::SettingsFile;
use rust_i18n::t;

use crate::background::{BackgroundStore, run_in_background};
use crate::pull_request::{pull_request_color, pull_request_text};
use crate::review::Review;

/// How often to see whether the session is still there.
const PAUSE_BETWEEN_CHECKS: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Links {
    pub(super) session: Option<LinkedSession>,
    pull_request: Option<PullRequest>,
    _updates: Vec<Task<()>>,
}

impl Links {
    /// Reads them now, and again for as long as the review is open. The review itself tells about settings with a
    /// mistake.
    pub(super) fn keep_reading(
        data_folder: &Arc<Path>,
        folder: PathBuf,
        branch: Option<String>,
        cx: &mut Context<Review>,
    ) -> Self {
        let session = keep_reading_session(data_folder.clone(), folder.clone(), cx);
        let pull_request =
            branch.map(|branch| keep_reading_pull_request(data_folder, folder, branch, cx));
        Self {
            _updates: pull_request.into_iter().chain([session]).collect(),
            ..Self::default()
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

fn keep_reading_pull_request(
    data_folder: &Path,
    folder: PathBuf,
    branch: String,
    cx: &mut Context<Review>,
) -> Task<()> {
    let settings = SettingsFile::in_folder(data_folder);
    cx.spawn(async move |review, cx| {
        let Ok(settings) = run_in_background(cx, move || settings.read()).await else {
            return;
        };
        let pause = Duration::from_secs(settings.pull_request_refresh_seconds);
        loop {
            let (folder, branch) = (folder.clone(), branch.clone());
            let read = run_in_background(cx, move || read_pull_request(&folder, &branch));
            // The inbox tells why GitHub can't be read. Until it can, the last answer stays.
            if let Ok(pull_request) = read.await {
                let shown = review.update(cx, |review, cx| {
                    review.links.pull_request = pull_request;
                    cx.notify();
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

    pub(super) fn show_pull_request(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let pull_request = self.links.pull_request.as_ref()?;
        let url = pull_request.url.clone();
        let text = pull_request_text(pull_request);
        let color = pull_request_color(pull_request.status, cx);
        Some(
            Button::new("pull-request")
                .ghost()
                .small()
                .flex_none()
                .tooltip(t!("pull_request.open_in_browser").to_string())
                .accessibility_label(text.clone())
                .child(div().text_color(color).child(text))
                .on_click(move |_, _, cx| cx.open_url(&url)),
        )
    }
}
