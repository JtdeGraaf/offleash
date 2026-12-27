//! What changed in a file that is made of parts in parts, such as a scene.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::DiffLinePosition;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{App, Context, Div, ParentElement as _, SharedString, Styled as _, div, rems};
use offleash_core::previews::{PartChange, PartFate, PropertyChange};
use rust_i18n::t;

use crate::jump::diff_side;
use crate::review::loaded::LoadedReview;

const FATE_WIDTH_REMS: f32 = 4.5;
/// How much further to the right a part is than the one it is in.
const STEP_REMS: f32 = 1.25;

pub(super) fn show_parts(
    path: &SharedString,
    parts: &[PartChange],
    most: usize,
    cx: &Context<LoadedReview>,
) -> Div {
    let quiet = cx.theme().muted_foreground;
    if parts.is_empty() {
        let text = t!("preview.same_parts").to_string();
        return div().text_color(quiet).child(text);
    }
    let more = parts.len().saturating_sub(most);
    let more = (more > 0).then(|| t!("preview.more_parts", count = more).to_string());
    let rows = parts.iter().take(most).map(|part| {
        let properties = part.properties.iter();
        div()
            .w_full()
            .child(show_part(path, part, cx))
            .children(properties.map(|property| show_property(part.depth, property, cx)))
    });
    div()
        .flex()
        .flex_col()
        .children(rows)
        .children(more.map(|more| div().px_2().text_color(quiet).child(more)))
}

/// A click goes to its line.
fn show_part(path: &SharedString, part: &PartChange, cx: &Context<LoadedReview>) -> Button {
    let quiet = cx.theme().muted_foreground;
    let (fate, color) = match part.fate {
        PartFate::Same => (String::new(), quiet),
        PartFate::New => (t!("outline.new").to_string(), cx.theme().success),
        PartFate::Changed => (t!("outline.changed").to_string(), quiet),
        PartFate::Moved(_) => (t!("preview.moved").to_string(), quiet),
        PartFate::Gone => (t!("outline.gone").to_string(), cx.theme().danger),
    };
    let from = match &part.fate {
        PartFate::Moved(from) => Some(t!("preview.moved_from", place = from).to_string()),
        _ => None,
    };
    let position = DiffLinePosition::new(path.clone(), diff_side(part.side()), part.line);
    let name = SharedString::from(&part.name);
    let is_same = part.fate == PartFate::Same;
    let name_color = if is_same {
        quiet
    } else {
        cx.theme().foreground
    };
    let details = [Some(part.kind.clone()), from].into_iter().flatten();
    let details = details.map(|text| div().truncate().text_color(quiet).child(text));
    Button::new(SharedString::from(format!(
        "part {path} {name}:{}",
        part.line
    )))
    .ghost()
    .small()
    .w_full()
    .overflow_hidden()
    .accessibility_label(name.clone())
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
                    .child(fate),
            )
            .child(
                div()
                    .flex_none()
                    .pl(rems(STEP_REMS * part.depth as f32))
                    .text_color(name_color)
                    .child(name),
            )
            .children(details),
    )
    .on_click(cx.listener(move |review, _, _, cx| review.show_line(position.clone(), cx)))
}

/// Such as `text: Buy → Order`.
fn show_property(depth: usize, property: &PropertyChange, cx: &App) -> Div {
    let (name, colors) = (&property.name, cx.theme());
    let (text, color) = match (&property.before, &property.now) {
        (Some(before), Some(now)) => (format!("{name}: {before} → {now}"), colors.muted_foreground),
        (None, Some(now)) => (format!("+ {name}: {now}"), colors.success),
        (Some(before), None) => (format!("− {name}: {before}"), colors.danger),
        (None, None) => (name.clone(), colors.muted_foreground),
    };
    div()
        .w_full()
        .truncate()
        .pl(rems(FATE_WIDTH_REMS + STEP_REMS * (depth + 1) as f32))
        .pr_2()
        .text_color(color)
        // A text of several lines would push the rest away.
        .child(text.replace('\n', " "))
}
