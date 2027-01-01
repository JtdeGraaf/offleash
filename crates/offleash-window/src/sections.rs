//! A part of a page, with a title above it.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::Button;
use gpui_kit::{App, Div, ParentElement as _, Styled as _, div};

/// Of a page to read or fill in. Longer lines are hard to follow.
pub const WIDEST_REMS: f32 = 60.;

pub fn show_section(title: String, cx: &App) -> Div {
    show_section_with(title, None, cx)
}

/// With something to do beside the title.
pub fn show_section_with(title: String, work: Option<Button>, cx: &App) -> Div {
    div().flex().flex_col().w_full().child(
        div()
            .flex()
            .gap_4()
            .pb_1()
            .mb_1()
            .text_sm()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_color(cx.theme().muted_foreground)
            .child(title)
            .children(work),
    )
}
