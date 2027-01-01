//! Something the reader has to know, above what is on screen.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{App, ClickEvent, Div, ParentElement as _, SharedString, Styled as _, Window, div};
use rust_i18n::t;

/// It goes away by itself, when it is no longer true.
pub fn show_notice(text: &SharedString, cx: &App) -> Div {
    let text = Label::new(text.clone()).text_color(cx.theme().warning);
    div().flex().flex_none().px_3().py_1().text_sm().child(text)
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
    show_notice(text, cx).items_center().gap_2().child(button)
}
