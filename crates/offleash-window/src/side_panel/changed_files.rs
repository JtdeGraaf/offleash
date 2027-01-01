//! The rows for changed files and their folders, with what the colour in front of a file tells.

use gpui_kit::assets;
use gpui_kit::component::diff::DiffFileStatus;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme};
use gpui_kit::{
    AnyElement, Context, Div, Hsla, IntoElement, ParentElement as _, SharedString, Styled as _,
    div, rems,
};
use offleash_core::reviewed::ReviewState;
use offleash_core::settings::ColorBy;
use rust_i18n::t;

use crate::reviewed_mark::{Mark, show_reviewed_mark};
use crate::side_panel::listed::{ListedChange, PanelEvent};
use crate::side_panel::row_look::{
    show_arrow, show_column, show_count_columns, show_depth, show_file_row, show_row,
    show_row_button,
};
use crate::side_panel::rows::{ListedFolder, Listing};
use crate::side_panel::{SidePanel, tell};

/// What a long name keeps in a narrow list.
const NAME_REMS: f32 = 4.;
/// About, for a name that is shorter than that.
const LETTER_IN_NAME_REMS: f32 = 0.4;
const LETTER_REMS: f32 = 0.75;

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
    /// Every file of the group is in the same folder, so its row tells that one.
    pub(super) is_in_folder_of_group: bool,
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
        let letters = name.chars().count() as f32;
        let least_room = (letters * LETTER_IN_NAME_REMS).min(NAME_REMS);
        // The rows above it tell the folder already.
        let folder = if Self::file_list(cx).folders || shown.is_in_folder_of_group {
            ""
        } else {
            folder
        };
        let folder = (!folder.is_empty()).then(|| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(quiet)
                .child(folder.to_owned())
        });
        // The tooltip has the words. They would leave no room for the name.
        let has_changed_again = change.state == ReviewState::ChangedSince;
        let changed_again = has_changed_again.then(|| {
            Icon::new(assets::IconName::RotateCw)
                .xsmall()
                .flex_none()
                .text_color(cx.theme().warning)
        });
        let tooltip = if has_changed_again {
            format!("{path}\n{}", t!("panel.changed_since"))
        } else {
            path.to_string()
        };
        // Not everyone can tell the colours apart.
        let letter = (Self::file_list(cx).color_by == ColorBy::Change)
            .then(|| show_status(change.status, cx.theme()));
        let text = div()
            .gap_2()
            .children(letter)
            .child(
                div()
                    .min_w(rems(least_room))
                    .truncate()
                    .text_color(name_color)
                    .child(name.to_owned()),
            )
            .children(folder)
            .children(changed_again)
            .children(show_count_columns(
                (change.added, change.removed),
                listing.most_lines,
                cx.theme(),
            ));
        let chosen_path = path.clone();
        let row = show_row_button(path.clone(), text, cx)
            .accessibility_label(tooltip.clone())
            .tooltip(tooltip)
            .on_click(tell(listed, move || {
                let path = chosen_path.clone();
                match list {
                    ChangeList::Group => PanelEvent::GroupFileChosen(path),
                    ChangeList::AllChanges => PanelEvent::ChangeChosen(path),
                }
            }));
        let mark = show_reviewed_mark(format!("reviewed {path}"), Mark::of(is_reviewed), cx)
            .on_click(tell(listed, move || {
                PanelEvent::ReviewToggled(path.clone())
            }));
        let is_shown = listing.is_file_on_screen(shown.review, &change.path);
        show_file_row(is_shown, self.color_of_change(shown, listing, cx), cx)
            .children(show_depth(shown.depth, cx))
            .child(show_column(Some(mark)))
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
        let name = div().min_w_0().truncate().child(folder.name.clone());
        let text = div()
            .gap_1()
            .text_color(cx.theme().muted_foreground)
            .child(show_arrow(Some(folder.is_open), cx))
            .child(name);
        let (review, path) = (folder.review, folder.path.clone());
        let button = show_row_button(SharedString::from(format!("folder {path}")), text, cx)
            .pl_0()
            .accessibility_label(path.clone())
            .tooltip(path.clone())
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.toggle_changed_folder(review, &path, cx);
            }));
        show_row(false, self.color_of_repository(folder.review, cx), cx)
            .children(show_depth(folder.depth, cx))
            .child(button)
            .into_any_element()
    }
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

/// They start again when there are more things than colours.
/// Red and green are left out, because those are for removed and added code.
fn color_of(number: usize, theme: &Theme) -> Hsla {
    let mut violet = theme.blue;
    violet.h = f32::midpoint(theme.blue.h, theme.magenta.h);
    let mut orange = theme.yellow;
    orange.h /= 2.;
    let colors = [
        theme.blue,
        theme.magenta,
        theme.yellow,
        theme.cyan,
        violet,
        orange,
    ];
    colors[number % colors.len()]
}
