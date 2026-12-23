//! What a review is connected to outside the code: the AI session that opened it, and its pull request.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::{AppContext as _, Context, IntoElement, ParentElement as _, Styled as _, Task, div};
use offleash_core::comments::WorktreeKey;
use offleash_core::pull_requests::{PullRequest, read_pull_request};
use offleash_core::sessions::{LinkedSession, Sessions};
use offleash_core::settings::{Settings, SettingsFile};
use rust_i18n::t;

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
    /// Reads them now, and again for as long as the review is open.
    pub(super) fn keep_reading(
        data_folder: &Path,
        folder: PathBuf,
        branch: Option<String>,
        cx: &mut Context<Review>,
    ) -> Self {
        // The review itself tells about settings with a mistake.
        let Ok(settings) = SettingsFile::in_folder(data_folder).read() else {
            return Self::default();
        };
        let session = keep_reading_session(data_folder, &folder, &settings, cx);
        let pull_request =
            branch.map(|branch| keep_reading_pull_request(folder, branch, &settings, cx));
        Self {
            _updates: session.into_iter().chain(pull_request).collect(),
            ..Self::default()
        }
    }
}

fn keep_reading_session(
    data_folder: &Path,
    folder: &Path,
    settings: &Settings,
    cx: &mut Context<Review>,
) -> Option<Task<()>> {
    let worktree = WorktreeKey::find(folder)?;
    let sessions = Sessions::open(data_folder).ok()?;
    let pause = Duration::from_millis(settings.refresh_milliseconds);
    Some(cx.spawn(async move |review, cx| {
        let mut known_version = None;
        let mut checked_at = Instant::now();
        loop {
            // A database that is busy for a moment gets another try.
            let version = sessions.version().ok();
            let is_due = checked_at.elapsed() > PAUSE_BETWEEN_CHECKS;
            if (version != known_version || is_due)
                && let Ok(session) = sessions.session_of(&worktree)
            {
                known_version = version;
                checked_at = Instant::now();
                let shown = review.update(cx, |review, cx| {
                    if review.links.session != session {
                        review.links.session = session;
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
            cx.background_executor().timer(pause).await;
        }
    }))
}

fn keep_reading_pull_request(
    folder: PathBuf,
    branch: String,
    settings: &Settings,
    cx: &mut Context<Review>,
) -> Task<()> {
    let pause = Duration::from_secs(settings.pull_request_refresh_seconds);
    cx.spawn(async move |review, cx| {
        loop {
            let (folder, branch) = (folder.clone(), branch.clone());
            let read = cx.background_spawn(async move { read_pull_request(&folder, &branch) });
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
