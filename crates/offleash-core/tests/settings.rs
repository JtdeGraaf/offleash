use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use offleash_core::settings::{EditorSettings, SettingsError, SettingsFile, WebApp};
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
fn removing_a_repository_leaves_the_others_and_the_users_own_settings() {
    let folder = TempDir::new().unwrap();
    let file = folder.path().join("settings.json");
    let own = r#"{ "activeDays": 30, "repositories": ["C:/shop", "C:/blog"] }"#;
    fs::write(&file, own).unwrap();

    let settings_file = SettingsFile::in_folder(folder.path());
    settings_file
        .remove_repository(Path::new("C:/shop"))
        .unwrap();

    let written: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        written,
        serde_json::json!({ "activeDays": 30, "repositories": ["C:/blog"] })
    );
}

#[test]
fn remembers_how_to_look_next_to_the_users_own_settings() {
    let folder = TempDir::new().unwrap();
    fs::write(
        folder.path().join("settings.json"),
        r#"{ "activeDays": 30 }"#,
    )
    .unwrap();
    let settings_file = SettingsFile::in_folder(folder.path());
    let before = settings_file.read().unwrap();
    assert!(!before.side_by_side && !before.hide_spaces);

    settings_file.set_side_by_side(true).unwrap();
    settings_file.set_hide_spaces(true).unwrap();

    let settings = settings_file.read().unwrap();
    assert!(settings.side_by_side && settings.hide_spaces);
    assert_eq!(settings.active_days, 30);
}

#[test]
fn saves_what_the_user_types_next_to_their_other_settings() {
    let folder = TempDir::new().unwrap();
    let own = r#"{ "editor": { "program": "idea" }, "notifications": { "show": false } }"#;
    fs::write(folder.path().join("settings.json"), own).unwrap();
    let file = SettingsFile::in_folder(folder.path());

    let editor = EditorSettings {
        program: "rider".to_owned(),
        arguments: vec![
            "--line".to_owned(),
            "{line}".to_owned(),
            "{path}".to_owned(),
        ],
    };
    file.set_editor(&editor).unwrap();
    file.set_active_days(30).unwrap();
    file.set_base_branches(&["trunk".to_owned()]).unwrap();
    file.set_fewest_files_to_explain(9).unwrap();
    file.set_shortest_work_to_tell(5).unwrap();

    let settings = file.read().unwrap();
    assert_eq!(settings.editor.program, "rider");
    assert_eq!(settings.editor.arguments, ["--line", "{line}", "{path}"]);
    assert_eq!(settings.active_days, 30);
    assert_eq!(settings.base_branches, ["trunk"]);
    assert_eq!(settings.explanations.fewest_files, 9);
    assert!(settings.explanations.ask);
    assert_eq!(settings.notifications.shortest_work_seconds, 5);
    assert!(!settings.notifications.show);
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
    for mistake in [
        r#"{ "activeDay": 30 }"#,
        r#"{ "ticketPattern": "(" }"#,
        r#"{ "updates": 5 }"#,
        "{",
    ] {
        let folder = TempDir::new().unwrap();
        let file = folder.path().join("settings.json");
        fs::write(&file, mistake).unwrap();
        let settings_file = SettingsFile::in_folder(folder.path());

        assert!(matches!(
            settings_file.read(),
            Err(SettingsError::Invalid(..))
        ));
        assert!(settings_file.add_repository(Path::new("C:/shop")).is_err());
        assert!(settings_file.set_check_for_updates(false).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), mistake);
    }
}

#[test]
fn a_file_with_the_mark_of_a_windows_editor_can_be_read_and_changed() {
    let folder = TempDir::new().unwrap();
    let text = "\u{feff}{ \"sideBySide\": true }";
    fs::write(folder.path().join("settings.json"), text).unwrap();
    let file = SettingsFile::in_folder(folder.path());

    file.set_hide_spaces(true).unwrap();

    let settings = file.read().unwrap();
    assert!(settings.side_by_side && settings.hide_spaces);
}

#[test]
fn changes_at_the_same_moment_are_all_kept() {
    let folder = TempDir::new().unwrap();
    let file = SettingsFile::in_folder(folder.path());
    let repositories: Vec<PathBuf> = (0..12)
        .map(|number| format!("repo{number}").into())
        .collect();

    thread::scope(|scope| {
        for repository in &repositories {
            scope.spawn(|| file.add_repository(repository).unwrap());
        }
    });

    let mut saved = file.read().unwrap().repositories;
    saved.sort();
    let mut expected = repositories.clone();
    expected.sort();
    assert_eq!(saved, expected);
}

#[test]
fn a_choice_in_a_group_keeps_the_rest_of_the_group() {
    let folder = TempDir::new().unwrap();
    let own = r#"{ "updates": { "everyHours": 5 } }"#;
    fs::write(folder.path().join("settings.json"), own).unwrap();
    let file = SettingsFile::in_folder(folder.path());

    file.set_check_for_updates(false).unwrap();

    let updates = file.read().unwrap().updates;
    assert!(!updates.check);
    assert_eq!(updates.every_hours, 5);
}

#[test]
fn the_browser_that_the_user_chose_is_tried_first() {
    let folder = TempDir::new().unwrap();
    let own = r#"{ "rendering": { "longestSeconds": 9, "web": { "browsers": ["a", "b", "c"], "width": 900 } } }"#;
    std::fs::write(folder.path().join("settings.json"), own).unwrap();
    let file = SettingsFile::in_folder(folder.path());

    file.set_first_browser("b").unwrap();

    let rendering = file.read().unwrap().rendering;
    assert_eq!(rendering.web.browsers_in_order(), ["b", "a", "c"]);
    assert_eq!((rendering.longest_seconds, rendering.web.width), (9, 900));
    file.set_first_browser("").unwrap();
    let web = file.read().unwrap().rendering.web;
    assert_eq!(web.browsers_in_order(), ["a", "b", "c"]);
}

#[test]
fn web_apps_are_added_changed_and_removed() {
    let folder = TempDir::new().unwrap();
    let own = r#"{ "rendering": { "web": { "width": 900 } } }"#;
    fs::write(folder.path().join("settings.json"), own).unwrap();
    let file = SettingsFile::in_folder(folder.path());
    let app = |folder: &str| {
        let app = r#"{ "repository": "/shop", "folder": "", "install": [], "installWhenChanged": [], "start": ["npm"],
            "environment": { "KEY": "secret" }, "address": "http://localhost", "pages": ["/"] }"#;
        let mut app: WebApp = serde_json::from_str(app).unwrap();
        app.folder = folder.to_owned();
        app
    };
    let folders = || {
        let apps = file.read().unwrap().rendering.web.apps.into_iter();
        apps.map(|app| app.folder).collect::<Vec<_>>()
    };

    file.save_web_app(&app("a"), None).unwrap();
    file.save_web_app(&app("b"), None).unwrap();
    file.save_web_app(&app("a"), None).unwrap();
    assert_eq!(folders(), ["a", "b"]);

    let shop = Path::new("/shop");
    file.save_web_app(&app("c"), Some((shop, "a"))).unwrap();
    assert_eq!(folders(), ["c", "b"]);
    file.save_web_app(&app("b"), Some((shop, "c"))).unwrap();
    assert_eq!(folders(), ["b"]);
    let web = file.read().unwrap().rendering.web;
    assert_eq!((&web.apps[0], web.width), (&app("b"), 900));

    file.remove_web_app(shop, "b").unwrap();
    assert!(folders().is_empty());
}

#[test]
fn a_file_is_made_once_and_never_emptied() {
    let folder = TempDir::new().unwrap();
    let file = SettingsFile::in_folder(folder.path());
    let path = file.make_file().unwrap().to_owned();
    assert_eq!(fs::read_to_string(&path).unwrap(), "{}\n");

    file.set_hide_spaces(true).unwrap();
    file.make_file().unwrap();

    assert!(file.read().unwrap().hide_spaces);
}
