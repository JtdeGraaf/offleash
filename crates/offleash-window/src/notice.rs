//! Something the reader has to know, above what is on screen.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::{App, ClickEvent, Div, ParentElement as _, SharedString, Styled as _, Window, div};
use rust_i18n::t;

/// It goes away by itself, when it is no longer true.
pub fn show_notice(text: &SharedString, cx: &App) -> Div {
    let icon = Icon::new(IconName::TriangleAlert).small();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .text_sm()
        .bg(cx.theme().muted)
        .border_b_1()
        .border_color(cx.theme().border)
        .child(icon.flex_none().text_color(cx.theme().warning))
        .child(div().flex_1().min_w_0().child(text.clone()))
}

/// It stays until the reader closes it, or something else has to be told.
pub fn show_closable_notice(
    id: &'static str,
    text: &SharedString,
    cx: &App,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let button = Button::new(id)
        .ghost()
        .xsmall()
        .icon(IconName::Close)
        .accessibility_label(t!("app.close_notice").to_string())
        .on_click(close);
    show_notice(text, cx).child(button)
}
