use std::fs;
use std::path::{Path, PathBuf};

use offleash_core::settings::{SettingsError, SettingsFile};
use tempfile::TempDir;

#[test]
fn starts_without_repositories() {
    let folder = TempDir::new().unwrap();

    let settings = SettingsFile::in_folder(folder.path()).read().unwrap();

    assert!(settings.repositories.is_empty());
    assert_eq!(settings.active_days, 7);
}

#[test]
fn adding_a_repository_keeps_the_users_own_settings() {
    let folder = TempDir::new().unwrap();
    let file = folder.path().join("settings.json");
    fs::write(&file, r#"{ "activeDays": 30 }"#).unwrap();
    let settings_file = SettingsFile::in_folder(folder.path());

    settings_file
        .add_repository(Path::new("C:/code/shop"))
        .unwrap();
    let settings = settings_file
        .add_repository(Path::new("C:/code/shop"))
        .unwrap();

    assert_eq!(settings.repositories, [PathBuf::from("C:/code/shop")]);
    assert_eq!(settings.active_days, 30);
    let written: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        written,
        serde_json::json!({ "activeDays": 30, "repositories": ["C:/code/shop"] })
    );
}

#[test]
fn remembers_side_by_side_next_to_the_users_own_settings() {
    let folder = TempDir::new().unwrap();
    fs::write(
        folder.path().join("settings.json"),
        r#"{ "activeDays": 30 }"#,
    )
    .unwrap();
    let settings_file = SettingsFile::in_folder(folder.path());
    assert!(!settings_file.read().unwrap().side_by_side);

    settings_file.set_side_by_side(true).unwrap();

    let settings = settings_file.read().unwrap();
    assert!(settings.side_by_side);
    assert_eq!(settings.active_days, 30);
}

#[test]
fn a_group_with_one_own_setting_keeps_its_other_defaults() {
    let folder = TempDir::new().unwrap();
    let own = r#"{ "history": { "commits": 5 }, "baseBranches": ["trunk"] }"#;
    fs::write(folder.path().join("settings.json"), own).unwrap();

    let settings = SettingsFile::in_folder(folder.path()).read().unwrap();

    assert_eq!(settings.history.commits, 5);
    assert_eq!(settings.history.largest_commit, 30);
    assert_eq!(settings.base_branches, ["trunk"]);
}

#[test]
fn a_mistake_in_the_file_is_an_error_and_never_overwritten() {
    for mistake in [r#"{ "activeDay": 30 }"#, r#"{ "ticketPattern": "(" }"#, "{"] {
        let folder = TempDir::new().unwrap();
        let file = folder.path().join("settings.json");
        fs::write(&file, mistake).unwrap();
        let settings_file = SettingsFile::in_folder(folder.path());

        assert!(matches!(
            settings_file.read(),
            Err(SettingsError::Invalid(..))
        ));
        assert!(settings_file.add_repository(Path::new("C:/shop")).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), mistake);
    }
}
