//! The mark for what the user reviewed. A list has one in every row, so it is quieter than a checkbox.

use gpui_kit::assets;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size};
use gpui_kit::{App, ElementId, Styled as _};
use rust_i18n::t;

const STRENGTH_OF_EMPTY: f32 = 0.45;

/// A click on it is for the caller.
pub fn show_reviewed_mark(id: impl Into<ElementId>, is_reviewed: bool, cx: &App) -> Button {
    let theme = cx.theme();
    let (icon, color) = if is_reviewed {
        (assets::IconName::CircleCheck, theme.success)
    } else {
        let quiet = theme.muted_foreground.opacity(STRENGTH_OF_EMPTY);
        (assets::IconName::Circle, quiet)
    };
    Button::new(id)
        .ghost()
        .xsmall()
        .icon(Icon::new(icon).with_size(Size::Medium).text_color(color))
        .toggled(is_reviewed)
        .accessibility_label(t!("review.reviewed").to_string())
}
