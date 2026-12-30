//! What a pattern finds in the repository now, for the user to decide about it.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, rems,
};
use offleash_core::notes::Tried;
use rust_i18n::t;

const MOST_HEIGHT_REMS: f32 = 12.;

/// Or why it could not be tried.
pub(super) fn show_tried(tried: &Result<Tried, SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    let tried = match tried {
        Ok(tried) => tried,
        Err(problem) => return div().text_color(theme.danger).child(problem.clone()),
    };
    let missed = tried.misses_comment.then(|| {
        div()
            .text_color(theme.warning)
            .child(t!("notes.misses_comment").to_string())
    });
    let count = tried.found.len();
    // That it misses the comment says more.
    let has_count = count > 0 || !tried.misses_comment;
    let count = match (count, tried.has_more) {
        (0, _) => t!("notes.finds_nothing"),
        (1, false) => t!("notes.finds_one"),
        (_, true) => t!("notes.finds_more", count = count),
        (_, false) => t!("notes.finds", count = count),
    };
    let quiet = theme.muted_foreground;
    let lines = tried.found.iter().map(|found| {
        let place = format!("{}:{}", found.place.path, found.place.line);
        let place = div().flex_none().text_color(quiet).child(place);
        let code = div().min_w_0().truncate().child(found.code.clone());
        div().flex().w_full().gap_3().child(place).child(code)
    });
    let lines = div()
        .id("found by note")
        .max_h(rems(MOST_HEIGHT_REMS))
        .overflow_y_scroll()
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .children(lines);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .children(missed)
        .children(has_count.then(|| div().text_color(quiet).child(count.to_string())))
        .child(lines)
}
