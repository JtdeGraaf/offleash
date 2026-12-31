//! Pull requests, wherever they are shown. `list.rs` has those of all repositories, and `in_review.rs` the one that a
//! review is about. Neither knows which host there is.

mod in_review;
mod list;
mod written;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, SharedString};
use offleash_core::pull_requests::{BranchPullRequest, PullRequestStatus};
use rust_i18n::t;

pub use crate::pull_requests::in_review::{
    PullRequestDescription, PullRequestInReview, show_way_to_website,
};
pub use crate::pull_requests::list::{PullRequestList, PullRequestReady};
pub use crate::pull_requests::written::show_written;

pub fn pull_request_text(pull_request: &BranchPullRequest) -> SharedString {
    let status = status_text(pull_request.status);
    format!("#{} {status}", pull_request.number).into()
}

fn status_text(status: PullRequestStatus) -> String {
    let status = match status {
        PullRequestStatus::Merged => t!("pull_request.merged"),
        PullRequestStatus::Closed => t!("pull_request.closed"),
        PullRequestStatus::ChecksFailed => t!("pull_request.checks_failed"),
        PullRequestStatus::ChangesRequested => t!("pull_request.changes_requested"),
        PullRequestStatus::Draft => t!("pull_request.draft"),
        PullRequestStatus::ChecksRunning => t!("pull_request.checks_running"),
        PullRequestStatus::Approved => t!("pull_request.approved"),
        PullRequestStatus::Open => t!("pull_request.open"),
    };
    status.to_string()
}

/// Only what needs the user stands out.
pub fn pull_request_color(status: PullRequestStatus, cx: &App) -> Hsla {
    match status {
        PullRequestStatus::ChecksFailed | PullRequestStatus::ChangesRequested => cx.theme().danger,
        PullRequestStatus::Approved => cx.theme().success,
        _ => cx.theme().muted_foreground,
    }
}

/// Such as `Sam · login → main`. An account that is gone has no name any more.
fn about_text(author: &str, branch: &str, target: &str) -> String {
    let branches = format!("{branch} → {target}");
    if author.is_empty() {
        branches
    } else {
        format!("{author} · {branches}")
    }
}
