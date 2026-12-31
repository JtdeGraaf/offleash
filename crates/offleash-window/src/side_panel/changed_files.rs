//! The rows for changed files and their folders, with what the colour in front of a file tells.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::diff::DiffFileStatus;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme};
use gpui_kit::{
    AnyElement, Context, Div, Entity, Hsla, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, relative, rems,
};
use offleash_core::reviewed::ReviewState;
use offleash_core::settings::ColorBy;
use rust_i18n::t;

use crate::side_panel::listed::{ListedChange, ListedReview, PanelEvent};
use crate::side_panel::rows::{ListedFolder, Listing};
use crate::side_panel::{
    LINE_HEIGHT, SidePanel, show_arrow, show_changed_again, show_counts, show_depth, tell,
};

const LETTER_REMS: f32 = 0.75;
/// Strong enough to see at once, and weak enough to read the text on it.
const COLOR_BEHIND_ROW: f32 = 0.22;
pub(super) const COLOR_BEHIND_SHOWN_ROW: f32 = 0.45;
/// Of the whole circle of colours.
const STEP_IN_BETWEEN: f32 = 0.09;

/// Where a changed file is listed, which decides where a click goes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ChangeList {
    Group,
    AllChanges,
}

pub(super) struct ShownChange<'a> {
    pub(super) change: &'a ListedChange,
    pub(super) review: usize,
    pub(super) depth: usize,
    pub(super) list: ChangeList,
}

impl SidePanel {
    pub(super) fn show_change(
        &self,
        shown: &ShownChange,
        listing: &Listing,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ShownChange { change, list, .. } = *shown;
        let listed = &self.reviews[shown.review].listed;
        let path = change.path.clone();
        let quiet = cx.theme().muted_foreground;
        let is_reviewed = change.is_reviewed();
        let name_color = if is_reviewed {
            quiet
        } else {
            cx.theme().foreground
        };
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", &path));
        // The rows above it tell the folder already.
        let folder = if Self::file_list(cx).folders {
            ""
        } else {
            folder
        };
        let changed_again =
            (change.state == ReviewState::ChangedSince).then(|| show_changed_again(cx));
        // Not everyone can tell the colours apart.
        let letter = (Self::file_list(cx).color_by == ColorBy::Change)
            .then(|| show_status(change.status, cx.theme()));
        let text = div()
            .flex()
            .w_full()
            .items_center()
            .gap_2()
            .line_height(relative(LINE_HEIGHT))
            .children(letter)
            .child(
                div()
                    .flex_none()
                    .text_color(name_color)
                    .child(name.to_owned()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(quiet)
                    .child(folder.to_owned()),
            )
            .children(changed_again)
            .children(show_counts(change.added, change.removed, cx.theme()));
        let chosen_path = path.clone();
        let row = Button::new(path.clone())
            .ghost()
            .small()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .accessibility_label(path.clone())
            .child(text)
            .on_click(tell(listed, move || {
                let path = chosen_path.clone();
                match list {
                    ChangeList::Group => PanelEvent::GroupFileChosen(path),
                    ChangeList::AllChanges => PanelEvent::ChangeChosen(path),
                }
            }));
        show_colored(self.color_of_change(shown, listing, cx))
            .items_center()
            .pl_1()
            .children(show_depth(shown.depth, cx))
            .child(show_mark(listed, path, is_reviewed))
            .child(row)
            .into_any_element()
    }

    /// Null when the user wants no colours.
    fn color_of_change(
        &self,
        shown: &ShownChange,
        listing: &Listing,
        cx: &Context<Self>,
    ) -> Option<Hsla> {
        let theme = cx.theme();
        match Self::file_list(cx).color_by {
            ColorBy::Nothing => None,
            ColorBy::Change => Some(look_of_status(shown.change.status, theme).1),
            ColorBy::FileType => Some(color_of(listing.file_type_of(&shown.change.path), theme)),
            ColorBy::Repository => self.color_of_repository(shown.review, cx),
        }
    }

    /// Null when the colours tell something else.
    pub(super) fn color_of_repository(&self, review: usize, cx: &Context<Self>) -> Option<Hsla> {
        (Self::file_list(cx).color_by == ColorBy::Repository).then(|| color_of(review, cx.theme()))
    }

    pub(super) fn show_folder(&self, folder: &ListedFolder, cx: &Context<Self>) -> AnyElement {
        let text = div()
            .flex()
            .w_full()
            .items_center()
            .gap_1()
            .line_height(relative(LINE_HEIGHT))
            .text_color(cx.theme().muted_foreground)
            .child(show_arrow(Some(folder.is_open)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(folder.name.clone()),
            );
        let (review, path) = (folder.review, folder.path.clone());
        let button = Button::new(SharedString::from(format!("folder {path}")))
            .ghost()
            .small()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .accessibility_label(path.clone())
            .child(text)
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.toggle_changed_folder(review, &path, cx);
            }));
        show_colored(self.color_of_repository(folder.review, cx))
            .pl_1()
            .children(show_depth(folder.depth, cx))
            .child(button)
            .into_any_element()
    }
}

fn show_mark(listed: &Entity<ListedReview>, path: SharedString, is_reviewed: bool) -> Checkbox {
    let told = tell(listed, {
        let path = path.clone();
        move || PanelEvent::ReviewToggled(path.clone())
    });
    Checkbox::new(SharedString::from(format!("reviewed {path}")))
        .small()
        .checked(is_reviewed)
        .accessibility_label(t!("review.reviewed").to_string())
        .on_change(told)
}

fn show_status(status: DiffFileStatus, theme: &Theme) -> Div {
    let (letter, color) = look_of_status(status, theme);
    div()
        .w(rems(LETTER_REMS))
        .flex_none()
        .text_color(color)
        .child(letter)
}

fn look_of_status(status: DiffFileStatus, theme: &Theme) -> (&'static str, Hsla) {
    match status {
        DiffFileStatus::Added | DiffFileStatus::Copied => ("A", theme.success),
        DiffFileStatus::Deleted => ("D", theme.danger),
        DiffFileStatus::Renamed => ("R", theme.link),
        DiffFileStatus::Conflicted => ("!", theme.danger),
        _ => ("M", theme.warning),
    }
}

/// A row with this colour behind all of it.
pub(super) fn show_colored(color: Option<Hsla>) -> Div {
    let row = div().flex().w_full();
    match color {
        Some(color) => row.bg(color.opacity(COLOR_BEHIND_ROW)),
        None => row,
    }
}

/// When there are more things than colours, the next ones are in between.
fn color_of(number: usize, theme: &Theme) -> Hsla {
    let colors = [
        theme.blue,
        theme.magenta,
        theme.yellow,
        theme.cyan,
        theme.green,
        theme.red,
    ];
    let mut color = colors[number % colors.len()];
    let round = number / colors.len();
    color.h = (color.h + round as f32 * STEP_IN_BETWEEN).fract();
    color
}
