//! What to read first of each group: the types and methods that are new, changed or gone.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::DiffLinePosition;
use gpui_kit::{Context, Div, ParentElement as _, SharedString, Styled as _, div, rems};
use offleash_core::outline::{Declaration, Fate, pick_telling};
use rust_i18n::t;

use crate::jump::diff_side;
use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;

const FATE_WIDTH_REMS: f32 = 4.5;

/// Null when no type or method changed in these files.
pub(super) fn show_outline(
    live: &LiveChanges,
    paths: &[String],
    cx: &Context<LoadedReview>,
) -> Option<Div> {
    let in_file = |path| live.outline.get(path).into_iter().flatten();
    let all: Vec<(&String, &Declaration)> = paths
        .iter()
        .flat_map(|path| in_file(path).map(move |declaration| (path, declaration)))
        .collect();
    let count = all.len();
    let picked = pick_telling(all, live.settings.declarations_on_overview, |one| one.1);
    if picked.is_empty() {
        return None;
    }
    let more = (count > picked.len()).then(|| {
        div()
            .px_2()
            .text_color(cx.theme().muted_foreground)
            .child(t!("outline.more", count = count - picked.len()).to_string())
    });
    let rows = picked
        .into_iter()
        .map(|(path, declaration)| show_declaration(path, declaration, cx));
    Some(
        div()
            .flex()
            .flex_col()
            .w_full()
            .pb_2()
            .children(rows)
            .children(more),
    )
}

/// A click goes to the code.
fn show_declaration(path: &str, declaration: &Declaration, cx: &Context<LoadedReview>) -> Button {
    let (fate, color) = match &declaration.fate {
        Fate::New => (t!("outline.new"), cx.theme().success),
        Fate::Changed => (t!("outline.changed"), cx.theme().muted_foreground),
        Fate::Moved(_) => (t!("preview.moved"), cx.theme().muted_foreground),
        Fate::Gone => (t!("outline.gone"), cx.theme().danger),
    };
    let side = diff_side(declaration.side());
    let position = DiffLinePosition::new(path.to_owned(), side, declaration.line);
    let name_of = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
    let file = match &declaration.fate {
        Fate::Moved(from) => format!("{} → {}", name_of(from), name_of(path)),
        Fate::New | Fate::Changed | Fate::Gone => name_of(path),
    };
    let id = SharedString::from(format!("{fate} {path}:{}", declaration.line));
    let code = SharedString::from(&declaration.code);
    Button::new(id)
        .ghost()
        .small()
        .w_full()
        .overflow_hidden()
        .accessibility_label(code.clone())
        .child(
            div()
                .flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .w(rems(FATE_WIDTH_REMS))
                        .text_color(color)
                        .child(fate.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(code),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(cx.theme().muted_foreground)
                        .child(file),
                ),
        )
        .on_click(cx.listener(move |review, _, _, cx| review.show_line(position.clone(), cx)))
}
