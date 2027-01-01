//! Every setting on the settings page: what it is called, where it is, and how it is read and saved.

use offleash_core::command_line::{read_command, write_command};
use offleash_core::settings::{EditorSettings, Settings, SettingsFile};
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::settings_page::keys::find_keys;

/// What a number can be at most. More than anybody needs, for days as well as seconds.
const LARGEST_NUMBER: u64 = 9999;

/// The parts of the page, in the order of the list on the left.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    General,
    Agents,
    Notes,
    WebApps,
    Trusted,
    Keys,
    About,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Setting {
    Switch(Switch),
    Text(TextSetting),
    /// Which one shows the pages of web apps.
    Browser,
}

/// One that is only on or off.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Switch {
    CheckForUpdates,
    AskForExplanations,
    ShowNotifications,
}

/// One that the user types.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TextSetting {
    Editor,
    BaseBranches,
    ActiveDays,
    FewestFiles,
    ShortestWork,
}

impl Section {
    pub(super) const ALL: [Self; 7] = [
        Self::General,
        Self::Agents,
        Self::Notes,
        Self::WebApps,
        Self::Trusted,
        Self::Keys,
        Self::About,
    ];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::General => "settings general",
            Self::Agents => "settings agents",
            Self::Notes => "settings notes",
            Self::WebApps => "settings web apps",
            Self::Trusted => "settings trusted",
            Self::Keys => "settings keys",
            Self::About => "settings about",
        }
    }

    pub(super) fn title(self) -> String {
        let title = match self {
            Self::General => t!("settings.general"),
            Self::Agents => t!("settings.agents"),
            Self::Notes => t!("notes.title"),
            Self::WebApps => t!("web_apps.title"),
            Self::Trusted => t!("settings.trusted"),
            Self::Keys => t!("keys.title"),
            Self::About => t!("settings.about"),
        };
        title.to_string()
    }

    pub(super) fn settings(self) -> &'static [Setting] {
        match self {
            Self::General => &[
                Setting::Text(TextSetting::Editor),
                Setting::Text(TextSetting::BaseBranches),
                Setting::Text(TextSetting::ActiveDays),
                Setting::Switch(Switch::CheckForUpdates),
            ],
            Self::Agents => &[
                Setting::Switch(Switch::AskForExplanations),
                Setting::Text(TextSetting::FewestFiles),
                Setting::Switch(Switch::ShowNotifications),
                Setting::Text(TextSetting::ShortestWork),
            ],
            Self::WebApps => &[Setting::Browser],
            Self::Notes | Self::Trusted | Self::Keys | Self::About => &[],
        }
    }

    /// `search` is in small letters.
    pub(super) fn has(self, search: &str) -> bool {
        self.title().to_lowercase().contains(search)
            || self.settings().iter().any(|setting| setting.has(search))
            || self == Self::Keys && !find_keys(search).is_empty()
    }
}

impl Setting {
    pub(super) fn title(self) -> String {
        let title = match self {
            Self::Switch(Switch::CheckForUpdates) => t!("settings.check_for_updates"),
            Self::Switch(Switch::AskForExplanations) => t!("settings.ask_for_explanations"),
            Self::Switch(Switch::ShowNotifications) => t!("settings.show_notifications"),
            Self::Text(TextSetting::Editor) => t!("settings.editor"),
            Self::Text(TextSetting::BaseBranches) => t!("settings.base_branches"),
            Self::Text(TextSetting::ActiveDays) => t!("settings.active_days"),
            Self::Text(TextSetting::FewestFiles) => t!("settings.fewest_files"),
            Self::Text(TextSetting::ShortestWork) => t!("settings.shortest_work"),
            Self::Browser => t!("settings.browser"),
        };
        title.to_string()
    }

    pub(super) fn hint(self) -> String {
        let hint = match self {
            Self::Switch(Switch::CheckForUpdates) => t!("settings.check_for_updates_hint"),
            Self::Switch(Switch::AskForExplanations) => t!("settings.ask_for_explanations_hint"),
            Self::Switch(Switch::ShowNotifications) => t!("settings.show_notifications_hint"),
            Self::Text(TextSetting::Editor) => t!("settings.editor_hint"),
            Self::Text(TextSetting::BaseBranches) => t!("settings.base_branches_hint"),
            Self::Text(TextSetting::ActiveDays) => t!("settings.active_days_hint"),
            Self::Text(TextSetting::FewestFiles) => t!("settings.fewest_files_hint"),
            Self::Text(TextSetting::ShortestWork) => t!("settings.shortest_work_hint"),
            Self::Browser => t!("settings.browser_hint"),
        };
        hint.to_string()
    }

    /// `search` is in small letters.
    pub(super) fn has(self, search: &str) -> bool {
        self.title().to_lowercase().contains(search) || self.hint().to_lowercase().contains(search)
    }
}

impl Switch {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::CheckForUpdates => "check-for-updates",
            Self::AskForExplanations => "ask-for-explanations",
            Self::ShowNotifications => "show-notifications",
        }
    }

    pub(super) fn is_on(self, settings: &Settings) -> bool {
        match self {
            Self::CheckForUpdates => settings.updates.check,
            Self::AskForExplanations => settings.explanations.ask,
            Self::ShowNotifications => settings.notifications.show,
        }
    }

    /// The reason is for the reader.
    pub(super) fn save(self, file: &SettingsFile, is_on: bool) -> Result<(), String> {
        let saved = match self {
            Self::CheckForUpdates => file.set_check_for_updates(is_on),
            Self::AskForExplanations => file.set_ask_for_explanations(is_on),
            Self::ShowNotifications => file.set_show_notifications(is_on),
        };
        saved.map_err(|error| error.text())
    }
}

impl TextSetting {
    pub(super) const ALL: [Self; 5] = [
        Self::Editor,
        Self::BaseBranches,
        Self::ActiveDays,
        Self::FewestFiles,
        Self::ShortestWork,
    ];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Editor => "editor command",
            Self::BaseBranches => "base branches",
            Self::ActiveDays => "active days",
            Self::FewestFiles => "fewest files",
            Self::ShortestWork => "shortest work",
        }
    }

    pub(super) fn is_number(self) -> bool {
        match self {
            Self::Editor | Self::BaseBranches => false,
            Self::ActiveDays | Self::FewestFiles | Self::ShortestWork => true,
        }
    }

    pub(super) fn read(self, settings: &Settings) -> String {
        match self {
            Self::Editor => {
                let program = [settings.editor.program.clone()];
                write_command(&[&program, settings.editor.arguments.as_slice()].concat())
            }
            Self::BaseBranches => settings.base_branches.join(", "),
            Self::ActiveDays => settings.active_days.to_string(),
            Self::FewestFiles => settings.explanations.fewest_files.to_string(),
            Self::ShortestWork => settings.notifications.shortest_work_seconds.to_string(),
        }
    }

    /// The reason is for the reader.
    pub(super) fn save(self, file: &SettingsFile, text: &str) -> Result<(), String> {
        let saved = match self {
            Self::Editor => file.set_editor(&read_editor(text)?),
            Self::BaseBranches => file.set_base_branches(&read_branches(text)?),
            Self::ActiveDays => file.set_active_days(read_number(text)?),
            Self::FewestFiles => file.set_fewest_files_to_explain(read_number(text)?),
            Self::ShortestWork => file.set_shortest_work_to_tell(read_number(text)?),
        };
        saved.map_err(|error| error.text())
    }
}

fn read_editor(text: &str) -> Result<EditorSettings, String> {
    let words = read_command(text).ok_or_else(|| t!("settings.open_quote").to_string())?;
    let (program, arguments) = words
        .split_first()
        .ok_or_else(|| t!("settings.no_editor").to_string())?;
    // Without it, every file would open an editor with nothing in it.
    if !arguments.iter().any(|argument| argument.contains("{path}")) {
        return Err(t!("settings.no_path").to_string());
    }
    Ok(EditorSettings {
        program: program.clone(),
        arguments: arguments.to_vec(),
    })
}

fn read_branches(text: &str) -> Result<Vec<String>, String> {
    let branches = text.split(',').map(str::trim);
    let branches = branches.filter(|branch| !branch.is_empty());
    let branches: Vec<String> = branches.map(ToOwned::to_owned).collect();
    if branches.is_empty() {
        return Err(t!("settings.no_branch").to_string());
    }
    Ok(branches)
}

fn read_number(text: &str) -> Result<u64, String> {
    let number = text.trim().parse().ok();
    number
        .filter(|number| (1..=LARGEST_NUMBER).contains(number))
        .ok_or_else(|| t!("settings.no_number", most = LARGEST_NUMBER).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_editor_needs_a_program_and_the_file() {
        let editor = read_editor("\"C:/My Tools/rider.exe\" --line {line} {path}").unwrap();

        assert_eq!(editor.program, "C:/My Tools/rider.exe");
        assert_eq!(editor.arguments, ["--line", "{line}", "{path}"]);
        for wrong in ["", "rider", "rider {line}", "rider \"{path}"] {
            assert!(read_editor(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn branches_are_between_commas() {
        assert_eq!(
            read_branches(" main, develop ,").unwrap(),
            ["main", "develop"]
        );
        assert!(read_branches(" , ").is_err());
    }

    #[test]
    fn a_number_is_whole_and_never_zero() {
        assert_eq!(read_number(" 14 "), Ok(14));
        for wrong in ["", "0", "-1", "1.5", "seven", "10000"] {
            assert!(read_number(wrong).is_err(), "{wrong}");
        }
    }
}
