//! How an AI session looks, wherever one is shown.

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::{
    App, ClickEvent, ElementId, Hsla, ParentElement as _, SharedString, Styled as _, Window, div,
};
use offleash_core::sessions::SessionStatus;
use rust_i18n::t;

fn status_text(status: SessionStatus) -> SharedString {
    let text = match status {
        SessionStatus::Working => t!("session.working"),
        SessionStatus::Waiting => t!("session.waiting"),
        SessionStatus::Stopped => t!("session.stopped"),
        SessionStatus::Closed => t!("session.closed"),
    };
    text.to_string().into()
}

fn status_color(status: SessionStatus, cx: &App) -> Hsla {
    match status {
        SessionStatus::Waiting => cx.theme().success,
        SessionStatus::Working | SessionStatus::Stopped | SessionStatus::Closed => {
            cx.theme().muted_foreground
        }
    }
}

/// A click opens the session itself.
pub fn show_status(
    id: impl Into<ElementId>,
    status: SessionStatus,
    cx: &App,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let text = status_text(status);
    let hint = format!("{} {}", status_hint(Some(status)), t!("session.open_hint"));
    let color = status_color(status, cx);
    // The border and the icon tell that it does something else than what it is on.
    Button::new(id)
        .outline()
        .xsmall()
        .tooltip(hint)
        .accessibility_label(format!("{text}: {}", t!("session.open")))
        .child(div().text_color(color).child(text))
        .child(Icon::new(IconName::ExternalLink).xsmall().text_color(color))
        .on_click(move |click, window, cx| {
            // What it is on opens the review.
            cx.stop_propagation();
            open(click, window, cx);
        })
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
