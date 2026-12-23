//! What a review is connected to outside the code: the AI session that opened it, and its pull request.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Task, div, rems,
};
use offleash_core::comments::WorktreeKey;
use offleash_core::pull_requests::{PullRequest, read_pull_request};
use offleash_core::sessions::{LinkedSession, Sessions};
use offleash_core::settings::{Settings, SettingsFile, find_data_folder};
use rust_i18n::t;

use crate::pull_request::{pull_request_color, pull_request_text};
use crate::review::Review;

const WIDEST_NAME_REMS: f32 = 16.;

#[derive(Default)]
pub(super) struct Links {
    session: Option<LinkedSession>,
    pull_request: Option<PullRequest>,
    _updates: Vec<Task<()>>,
}

impl Links {
    /// Reads them now, and again for as long as the review is open.
    pub(super) fn keep_reading(
        folder: PathBuf,
        branch: Option<String>,
        cx: &mut Context<Review>,
    ) -> Self {
        // The review itself tells about settings with a mistake.
        let Ok(settings) = SettingsFile::find().and_then(|file| file.read()) else {
            return Self::default();
        };
        let session = keep_reading_session(folder.clone(), &settings, cx);
        let pull_request =
            branch.map(|branch| keep_reading_pull_request(folder, branch, &settings, cx));
        Self {
            _updates: session.into_iter().chain(pull_request).collect(),
            ..Self::default()
        }
    }
}

fn keep_reading_session(
    folder: PathBuf,
    settings: &Settings,
    cx: &mut Context<Review>,
) -> Option<Task<()>> {
    let worktree = WorktreeKey::find(&folder)?;
    let sessions = Sessions::open(&find_data_folder().ok()?).ok()?;
    let pause = Duration::from_millis(settings.refresh_milliseconds);
    Some(cx.spawn(async move |review, cx| {
        let mut known_version = None;
        loop {
            // A database that is busy for a moment gets another try.
            let version = sessions.version().ok();
            if version != known_version
                && let Ok(session) = sessions.session_of(&worktree)
            {
                known_version = version;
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
    pub(super) fn show_session(&self, cx: &Context<Self>) -> AnyElement {
        let (name, hint) = match &self.links.session {
            Some(LinkedSession { name, .. }) => {
                let name = name.clone();
                let unnamed = || t!("session.unnamed").to_string();
                (
                    name.unwrap_or_else(unnamed),
                    t!("session.linked_hint").to_string(),
                )
            }
            None => (
                t!("session.none").to_string(),
                t!("session.none_hint").to_string(),
            ),
        };
        let color = match self.links.session {
            Some(_) => cx.theme().foreground,
            None => cx.theme().muted_foreground,
        };
        div()
            .id("session")
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .max_w(rems(WIDEST_NAME_REMS))
            .text_color(color)
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .child(Icon::new(IconName::Bot).small().flex_none())
            .child(div().min_w_0().truncate().child(name))
            .into_any_element()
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
                .tooltip(t!("pull_request.open_in_browser").to_string())
                .accessibility_label(text.clone())
                .child(div().text_color(color).child(text))
                .on_click(move |_, _, cx| cx.open_url(&url)),
        )
    }
}
