//! The question mark in the tab bar, with the keys that make reviewing fast.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{Anchor, App, IntoElement, ParentElement as _, Styled as _, div, rems};
use rust_i18n::t;

const KEYS_WIDTH_REMS: f32 = 9.;

pub fn show_keys() -> impl IntoElement {
    let question = Button::new("keys")
        .ghost()
        .small()
        .label("?")
        .tooltip(t!("keys.title").to_string());
    Popover::new("keys-list")
        .anchor(Anchor::TopRight)
        .trigger(question)
        .content(|_, _, cx| show_list(cx))
}

fn show_list(cx: &App) -> impl IntoElement + use<> {
    let keys = [
        ("F7, Shift+F7", t!("keys.changes")),
        ("Alt+Enter", t!("keys.finish_group")),
        ("Shift+Alt+Enter", t!("keys.finish_file")),
        ("Ctrl+Z", t!("keys.undo")),
        ("Alt+C", t!("keys.comment")),
        ("Ctrl+Shift+S", t!("keys.picture")),
        ("F8", t!("keys.next_for_you")),
        ("Alt+Up, Alt+Down", t!("keys.groups")),
        ("Alt+Left, Alt+Right", t!("keys.history")),
        ("Ctrl+F, F3", t!("keys.search")),
        ("Ctrl+Shift+F", t!("keys.search_all")),
        ("F4", t!("keys.editor")),
        ("Ctrl+Tab, Ctrl+W", t!("keys.tabs")),
        ("Escape", t!("keys.close")),
    ];
    let rows = keys.map(|(key, does)| {
        let key = div()
            .flex_none()
            .w(rems(KEYS_WIDTH_REMS))
            .text_color(cx.theme().muted_foreground)
            .child(key);
        let does = div().flex_1().min_w_0().child(does.to_string());
        div().flex().gap_3().child(key).child(does)
    });
    let clicks = div()
        .pt_2()
        .text_color(cx.theme().muted_foreground)
        .child(t!("keys.clicks").to_string());
    div()
        .flex()
        .flex_col()
        .w_96()
        .gap_1()
        .children(rows)
        .child(clicks)
}
