//! How a row of the list looks. Every list uses the same columns, so marks, arrows and lines are below each other.

use gpui_kit::component::button::{
    Button, ButtonCustomVariant, ButtonRounded, ButtonVariants as _,
};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, Theme};
use gpui_kit::{
    App, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, div, relative, rems, transparent_black,
};

use crate::side_panel::LINE_HEIGHT;

const ROW_REMS: f32 = 1.75;
const COLUMN_REMS: f32 = 1.25;
/// Half a column, without half of the line.
const BEFORE_LINE_REMS: f32 = 0.5625;
const SIDE_REMS: f32 = 0.5;
/// Of a digit or a sign.
const CHARACTER_REMS: f32 = 0.53;
/// The middle of small letters is lower than the middle of the row.
const DROP_REMS: f32 = 0.0625;
/// Only a hint. The names have the attention.
const COLOR_BEHIND_ROW: f32 = 0.09;
const COLOR_BEHIND_HOVERED_ROW: f32 = 0.13;
const COLOR_BEHIND_SHOWN_ROW: f32 = 0.16;
const STRENGTH_OF_LINES: f32 = 0.5;

/// `color` is null when the colours don't tell anything about it.
pub(super) fn show_row(is_shown: bool, color: Option<Hsla>, cx: &App) -> Div {
    let theme = cx.theme();
    let behind = |strength, plain| color.map_or(plain, |color: Hsla| color.opacity(strength));
    if is_shown {
        return show_empty_row()
            .border_color(theme.list_active_border)
            .bg(behind(COLOR_BEHIND_SHOWN_ROW, theme.accent));
    }
    let hovered = behind(COLOR_BEHIND_HOVERED_ROW, theme.list_hover);
    show_empty_row()
        .bg(behind(COLOR_BEHIND_ROW, transparent_black()))
        .hover(move |row| row.bg(hovered))
}

/// Of the file the reader is at. Quieter than the row of its group.
pub(super) fn show_file_row(is_shown: bool, color: Option<Hsla>, cx: &App) -> Div {
    let row = show_row(false, color, cx);
    if !is_shown {
        return row;
    }
    let theme = cx.theme();
    let background = color.map_or(theme.list_hover, |color| {
        color.opacity(COLOR_BEHIND_HOVERED_ROW)
    });
    row.border_color(theme.list_active_border).bg(background)
}

/// Above the rows it is about. A click on it does nothing.
pub(super) fn show_heading(text: impl IntoElement, color: Option<Hsla>, cx: &App) -> Div {
    let behind = color.map_or(transparent_black(), |color| color.opacity(COLOR_BEHIND_ROW));
    show_empty_row()
        .bg(behind)
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

fn show_empty_row() -> Div {
    div()
        .flex()
        .items_center()
        .w_full()
        .h(rems(ROW_REMS))
        .pl(rems(SIDE_REMS))
        .border_l_2()
        .border_color(transparent_black())
        .text_sm()
}

/// What a click on the row does. The row itself shows that the mouse is on it.
pub(super) fn show_row_button(id: impl Into<ElementId>, text: Div, cx: &App) -> Button {
    let text = text
        .flex()
        .items_center()
        .w_full()
        .line_height(relative(LINE_HEIGHT));
    Button::new(id)
        .custom(ButtonCustomVariant::new(cx))
        .small()
        .flex_1()
        .h_full()
        .min_w_0()
        .pl_1()
        .pr(rems(SIDE_REMS))
        // Makes the line of the keyboard focus fall inside the row, where nothing cuts it off.
        .border_1()
        .rounded(ButtonRounded::None)
        .overflow_hidden()
        .child(text)
}

/// The room in front of a name, for a mark, an arrow or an icon.
pub(super) fn show_column(inside: Option<impl IntoElement>) -> Div {
    div()
        .relative()
        .top(rems(DROP_REMS))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(rems(COLUMN_REMS))
        .children(inside)
}

/// Null for a file.
pub(super) fn show_arrow(is_open: Option<bool>, cx: &App) -> Div {
    let quiet = cx.theme().muted_foreground;
    show_column(is_open.map(|is_open| {
        let name = if is_open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        Icon::new(name).small().text_color(quiet)
    }))
}

/// One vertical line for each level above a row, below the middle of the mark or arrow of that level.
pub(super) fn show_depth(depth: usize, cx: &App) -> impl Iterator<Item = Div> + use<> {
    let color = cx.theme().input.opacity(STRENGTH_OF_LINES);
    (0..depth).map(move |_| {
        div()
            .flex_none()
            .h_full()
            .w(rems(COLUMN_REMS - BEFORE_LINE_REMS))
            .ml(rems(BEFORE_LINE_REMS))
            .border_l_1()
            .border_color(color)
    })
}

/// Below each other in all rows, with room for the `most` lines of one file.
/// Null for a file without lines, such as a picture.
pub(super) fn show_count_columns(
    (added, removed): (usize, usize),
    most: (usize, usize),
    theme: &Theme,
) -> Option<Div> {
    if (added, removed) == (0, 0) {
        return None;
    }
    let column = |color, sign, count, most: usize| {
        let characters = most.checked_ilog10().map_or(0, |tens| tens + 2);
        let text = (count > 0).then(|| format!("{sign}{count}"));
        div()
            .flex()
            .justify_end()
            .min_w(rems(characters as f32 * CHARACTER_REMS))
            .text_color(color)
            .children(text)
    };
    let counts = div()
        .flex()
        .flex_none()
        .ml_auto()
        .gap_2()
        .child(column(theme.success, "+", added, most.0))
        .child(column(theme.danger, "−", removed, most.1));
    Some(counts)
}

/// Behind a name in a row that is about more than one repository.
pub(super) fn show_name_on_color(color: Option<Hsla>, name: Div, theme: &Theme) -> Div {
    match color {
        Some(color) => name
            .px_1()
            .rounded(theme.radius)
            .bg(color.opacity(COLOR_BEHIND_SHOWN_ROW)),
        None => name,
    }
}
