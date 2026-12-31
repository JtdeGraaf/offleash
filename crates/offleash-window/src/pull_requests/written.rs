//! What people wrote on a pull request, with its headings, lists and code.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::{App, ImageSource, SharedString, rems};

/// Of the text around it. A heading of others never stands out more than the titles of Offleash.
const HEADING_SIZE: f32 = 1.;
const PARAGRAPH_GAP_REMS: f32 = 0.5;
const FENCES: [&str; 2] = ["```", "~~~"];

/// It is only shown. Its links open in the browser, and it never loads anything.
pub fn show_written(id: impl Into<SharedString>, text: &str, cx: &App) -> TextView {
    // As large as `text_sm`.
    let text_size = cx.theme().font_size * 0.875;
    let style = TextViewStyle::default()
        .paragraph_gap(rems(PARAGRAPH_GAP_REMS))
        .heading_font_size(move |_, _| text_size * HEADING_SIZE);
    TextView::markdown(id.into(), keep_line_ends(text))
        .style(style)
        .selectable(true)
        .image_source(|_| ImageSource::from("no picture"))
        .on_link_click(|link, _, _, cx| {
            if link.starts_with("https://") {
                cx.open_url(link);
            }
        })
}

/// Markdown joins lines, but the websites show them as they were written.
fn keep_line_ends(text: &str) -> String {
    let mut fence = None;
    let lines = text.lines().map(|line| {
        let start = line.trim_start();
        let is_code = fence.is_some();
        match fence {
            Some(end) if start.starts_with(end) => fence = None,
            None => fence = FENCES.into_iter().find(|fence| start.starts_with(fence)),
            Some(_) => {}
        }
        if is_code || fence.is_some() || start.is_empty() {
            line.to_owned()
        } else {
            format!("{}  ", line.trim_end())
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_stay_apart_but_code_stays_as_it_is() {
        assert_eq!(
            keep_line_ends("One\ntwo\n\n```rust\nlet a = 1;\n```\nthree"),
            "One  \ntwo  \n\n```rust\nlet a = 1;\n```\nthree  "
        );
    }
}
