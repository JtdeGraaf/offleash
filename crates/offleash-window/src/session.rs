//! How an AI session looks, wherever one is shown.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, SharedString};
use offleash_core::sessions::SessionStatus;
use rust_i18n::t;

pub fn status_text(status: SessionStatus) -> SharedString {
    let text = match status {
        SessionStatus::Working => t!("session.working"),
        SessionStatus::Waiting => t!("session.waiting"),
        SessionStatus::Stopped => t!("session.stopped"),
        SessionStatus::Closed => t!("session.closed"),
    };
    text.to_string().into()
}

pub fn status_color(status: SessionStatus, cx: &App) -> Hsla {
    match status {
        SessionStatus::Working => cx.theme().link,
        SessionStatus::Waiting => cx.theme().success,
        SessionStatus::Stopped | SessionStatus::Closed => cx.theme().muted_foreground,
    }
}

/// What happens with a comment now.
pub fn status_hint(status: Option<SessionStatus>) -> SharedString {
    let text = match status {
        Some(SessionStatus::Working) => t!("session.working_hint"),
        Some(SessionStatus::Waiting) => t!("session.waiting_hint"),
        Some(SessionStatus::Stopped) => t!("session.stopped_hint"),
        Some(SessionStatus::Closed) => t!("session.closed_hint"),
        None => t!("session.unknown_hint"),
    };
    text.to_string().into()
}
