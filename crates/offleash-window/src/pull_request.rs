//! How a pull request looks, wherever one is shown.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, SharedString};
use offleash_core::pull_requests::{PullRequest, PullRequestStatus};
use rust_i18n::t;

pub fn pull_request_text(pull_request: &PullRequest) -> SharedString {
    let status = match pull_request.status {
        PullRequestStatus::Merged => t!("pull_request.merged"),
        PullRequestStatus::Closed => t!("pull_request.closed"),
        PullRequestStatus::ChecksFailed => t!("pull_request.checks_failed"),
        PullRequestStatus::ChangesRequested => t!("pull_request.changes_requested"),
        PullRequestStatus::Draft => t!("pull_request.draft"),
        PullRequestStatus::ChecksRunning => t!("pull_request.checks_running"),
        PullRequestStatus::Approved => t!("pull_request.approved"),
        PullRequestStatus::Open => t!("pull_request.open"),
    };
    format!("#{} {status}", pull_request.number).into()
}

/// Only what needs the user stands out.
pub fn pull_request_color(status: PullRequestStatus, cx: &App) -> Hsla {
    match status {
        PullRequestStatus::ChecksFailed | PullRequestStatus::ChangesRequested => cx.theme().danger,
        PullRequestStatus::Approved => cx.theme().success,
        _ => cx.theme().muted_foreground,
    }
}
