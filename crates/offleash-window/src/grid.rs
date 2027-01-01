//! Every list with columns: the names of the columns above it, and quiet lines between the rows and the columns.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::{
    Button, ButtonCustomVariant, ButtonRounded, ButtonVariants as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement as _, Styled as _, div,
    relative, rems,
};

/// The lines help the eye, and the content has the attention.
const STRENGTH_OF_LINES: f32 = 0.5;
/// A button has lines without room for a tail, such as the one of a g.
const LINE_HEIGHT: f32 = 1.3;
/// Beside the content of a cell.
const SIDE_REMS: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Width {
    /// A share of what the others leave. Together at least one, or some of it stays empty.
    Share(f32),
    Rems(f32),
}

pub struct Grid {
    columns: Vec<(String, Width)>,
}

impl Grid {
    /// The name is empty for a column with buttons.
    pub fn new(columns: impl IntoIterator<Item = (String, Width)>) -> Self {
        Self {
            columns: columns.into_iter().collect(),
        }
    }

    pub fn show_heading(&self, cx: &App) -> Div {
        let names = self.columns.iter().map(|(name, _)| name.clone());
        self.show_cells(0, names.map(|name| div().truncate().child(name)), cx)
            .flex_none()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .border_b_1()
            .border_color(cx.theme().border)
    }

    /// One for each column, from the column `first` on.
    pub fn show_cells(
        &self,
        first: usize,
        cells: impl IntoIterator<Item = impl IntoElement>,
        cx: &App,
    ) -> Div {
        let columns = self.columns.iter().enumerate().skip(first);
        let cells = columns.zip(cells).map(|((number, (name, width)), inside)| {
            let cell = div()
                .flex()
                .flex_col()
                .justify_center()
                .min_w_0()
                .overflow_hidden()
                .px(rems(SIDE_REMS))
                .py_1p5()
                // Buttons are the end of the row, and not a column.
                .when(number > 0 && !name.is_empty(), |cell| {
                    cell.border_l_1().border_color(line_color(cx))
                })
                .child(inside);
            match *width {
                Width::Rems(width) => cell.flex_none().w(rems(width)),
                Width::Share(share) => {
                    let mut cell = cell.flex_1();
                    cell.style().flex_grow = Some(share);
                    cell
                }
            }
        });
        div()
            .flex()
            .w_full()
            .line_height(relative(LINE_HEIGHT))
            .children(cells)
    }

    /// Cells that are one button together. Those of the last columns can be beside it.
    pub fn show_button(
        &self,
        id: impl Into<ElementId>,
        cells: impl IntoIterator<Item = impl IntoElement>,
        cx: &App,
    ) -> Button {
        let look = ButtonCustomVariant::new(cx)
            .hover(cx.theme().list_hover)
            .active(cx.theme().list_active);
        Button::new(id)
            .custom(look)
            .flex_1()
            .min_w_0()
            .h_auto()
            .p_0()
            .rounded(ButtonRounded::None)
            .child(self.show_cells(0, cells, cx))
    }
}

/// Around the heading and the rows. The text in the first column starts where the text above the grid does.
pub fn show_grid() -> Div {
    div().flex().flex_col().flex_none().mx(rems(-SIDE_REMS))
}

/// With a line below it.
pub fn show_grid_row(cx: &App) -> Div {
    let row = div().flex().flex_none().w_full().border_b_1();
    row.border_color(line_color(cx))
}

/// Above the rows that belong together.
pub fn show_grid_group(title: String, cx: &App) -> Div {
    show_grid_row(cx)
        .px(rems(SIDE_REMS))
        .pt_4()
        .pb_1p5()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

pub fn line_color(cx: &App) -> Hsla {
    cx.theme().border.opacity(STRENGTH_OF_LINES)
}
