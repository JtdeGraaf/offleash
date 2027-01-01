//! The menu with what is rarely needed, so a screen only shows the main thing to do.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::{Context, ElementId, Entity, Window};
use rust_i18n::t;

/// The three dots. Always the last one in its row, so the user knows where to look.
pub fn show_more(id: impl Into<ElementId>) -> Button {
    let text = t!("window.more").to_string();
    Button::new(id)
        .ghost()
        .small()
        .icon(IconName::Ellipsis)
        .tooltip(text.clone())
        .accessibility_label(text)
}

/// Does nothing when its owner was closed while the menu was open.
pub fn menu_item<T: 'static>(
    text: impl ToString,
    owner: &Entity<T>,
    act: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> PopupMenuItem {
    let owner = owner.downgrade();
    PopupMenuItem::new(text.to_string()).on_click(move |_, window, cx| {
        let _ = owner.update(cx, |owner, cx| act(owner, window, cx));
    })
}
