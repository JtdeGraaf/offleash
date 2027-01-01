//! The keys that make reviewing fast.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Div, ParentElement as _, Styled as _, div};
use rust_i18n::t;

use crate::grid::{Grid, Width, show_grid, show_grid_row};

/// Each key with what it does.
pub(super) fn all_keys() -> Vec<(&'static str, String)> {
    let keys = [
        ("F7, Shift+F7", t!("keys.changes")),
        ("Alt+Up, Alt+Down", t!("keys.groups")),
        ("Alt+Enter", t!("keys.finish_group")),
        ("Shift+Alt+Enter", t!("keys.finish_file")),
        ("Ctrl+Z", t!("keys.undo")),
        ("Alt+C", t!("keys.comment")),
        ("F4", t!("keys.editor")),
        ("F8", t!("keys.next_for_you")),
        ("Ctrl+Shift+S", t!("keys.picture")),
        ("Ctrl+F, F3", t!("keys.search")),
        ("Ctrl+Shift+F", t!("keys.search_all")),
        ("Alt+Left, Alt+Right", t!("keys.history")),
        ("Ctrl+Tab, Ctrl+W", t!("keys.tabs")),
        ("Ctrl+,", t!("settings.title")),
        ("Escape", t!("keys.close")),
    ];
    let keys = keys.into_iter();
    keys.map(|(key, does)| (key, does.to_string())).collect()
}

/// `search` is in small letters.
pub(super) fn find_keys(search: &str) -> Vec<(&'static str, String)> {
    let mut keys = all_keys();
    keys.retain(|(key, does)| {
        key.to_lowercase().contains(search) || does.to_lowercase().contains(search)
    });
    keys
}

pub(super) fn show_keys(keys: Vec<(&'static str, String)>, cx: &App) -> Div {
    let grid = Grid::new([
        (t!("grid.does").to_string(), Width::Share(1.)),
        (t!("grid.keys").to_string(), Width::Rems(12.)),
    ]);
    let rows = keys.into_iter().map(|(key, does)| {
        let key = div().text_color(cx.theme().muted_foreground).child(key);
        show_grid_row(cx).child(grid.show_cells(0, [div().child(does), key], cx))
    });
    show_grid().child(grid.show_heading(cx)).children(rows)
}
