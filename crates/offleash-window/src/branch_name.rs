//! Branch names, which can be longer than there is room for.

use gpui_kit::{Div, ParentElement as _, Styled as _, div};

/// The end stays in sight. In a stack the names differ only there.
const LETTERS_AT_THE_END: usize = 12;

/// Leaves out the middle when there is no room for all of it.
pub fn show_branch_name(name: &str) -> Div {
    let letters = name.char_indices().rev();
    let split = letters.map(|(start, _)| start).nth(LETTERS_AT_THE_END - 1);
    let (start, end) = name.split_at(split.unwrap_or_default());
    div()
        .flex()
        .min_w_0()
        .child(div().min_w_0().truncate().child(start.to_owned()))
        .child(div().flex_none().child(end.to_owned()))
}
