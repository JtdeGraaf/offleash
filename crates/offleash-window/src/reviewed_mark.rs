//! The mark for what the user reviewed. A list has one in every row, so it is quieter than a checkbox.

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{App, ElementId, ParentElement as _, Styled as _, div, rems};
use rust_i18n::t;

// As round as the buttons, which the squares of the kit are not.
const TO_REVIEW: &[u8] = include_bytes!("../assets/marks/to-review.svg");
const PARTLY: &[u8] = include_bytes!("../assets/marks/partly.svg");
const REVIEWED: &[u8] = include_bytes!("../assets/marks/reviewed.svg");

/// As wide as it is high.
const MARK_REMS: f32 = 1.25;
const ICON_REMS: f32 = 0.9375;
/// Quiet, with the 3:1 contrast that a control needs.
const STRENGTH_OF_EMPTY: f32 = 0.65;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    ToReview,
    /// Some of the files in a group.
    Partly,
    Reviewed,
}

impl Mark {
    pub fn of(is_reviewed: bool) -> Self {
        if is_reviewed {
            Self::Reviewed
        } else {
            Self::ToReview
        }
    }

    pub fn of_files(is_reviewed: bool, reviewed: usize) -> Self {
        if !is_reviewed && reviewed > 0 {
            return Self::Partly;
        }
        Self::of(is_reviewed)
    }
}

/// A click on it is for the caller.
pub fn show_reviewed_mark(id: impl Into<ElementId>, mark: Mark, cx: &App) -> Button {
    show_mark(id, mark, cx).px_0().w(rems(MARK_REMS))
}

pub fn show_reviewed_mark_with_text(id: impl Into<ElementId>, mark: Mark, cx: &App) -> Button {
    let text = div()
        .text_color(cx.theme().foreground)
        .child(t!("review.reviewed").to_string());
    show_mark(id, mark, cx).child(text)
}

fn show_mark(id: impl Into<ElementId>, mark: Mark, cx: &App) -> Button {
    let theme = cx.theme();
    let quiet = theme.muted_foreground;
    let (icon, color, hovered) = match mark {
        Mark::ToReview => {
            let color = quiet.opacity(STRENGTH_OF_EMPTY);
            (TO_REVIEW, color, theme.foreground)
        }
        Mark::Partly => (PARTLY, quiet, theme.foreground),
        Mark::Reviewed => (REVIEWED, theme.success, theme.success),
    };
    let look = ButtonCustomVariant::new(cx)
        .foreground(color)
        .hover_foreground(hovered);
    Button::new(id)
        .custom(look)
        .xsmall()
        // As an icon of the button it would be smaller.
        .child(Icon::empty().data(icon).size(rems(ICON_REMS)))
        .toggled(mark == Mark::Reviewed)
        .accessibility_label(t!("review.reviewed").to_string())
}
