//! Which programs with a window Offleash finds. Opening one is tested with the real program of the window.
#![cfg(windows)]

mod repository;

use std::fs;
use std::path::Path;

use offleash_core::rendering::desktop::{find_desktop_programs, steps_to_open};
use offleash_core::running::progress::Step;
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::version::Version;
use serde_json::json;
use tempfile::TempDir;

use repository::worktree_with_one_commit;

#[test]
fn programs_with_a_window_are_found_by_their_project_file() {
    let worktree = worktree_with_one_commit();
    let root = worktree.path();
    for (file, content) in [
        (
            "apps/desk/Cargo.toml",
            "[dependencies]\ngpui-kit.workspace = true\n",
        ),
        ("apps/desk/src/main.rs", ""),
        // A library for windows, and a program without one.
        ("apps/parts/Cargo.toml", "[dependencies]\ngpui = \"1\"\n"),
        (
            "apps/tool/Cargo.toml",
            "[dependencies]\n# For gpui.\nserde = \"1\"\n",
        ),
        ("apps/tool/src/main.rs", ""),
        (
            "Till/Till.csproj",
            "<OutputType>WinExe</OutputType><UseWPF>true</UseWPF>",
        ),
        ("TillParts/TillParts.csproj", "<UseWPF>true</UseWPF>"),
        (
            "chat/package.json",
            r#"{"scripts":{"start":"electron ."},"devDependencies":{"electron":"1"}}"#,
        ),
        ("site/package.json", r#"{"scripts":{"start":"vite"}}"#),
    ] {
        write(root, file, content);
    }

    let found = find_desktop_programs(
        root,
        &Version::Worktree,
        &settings(json!({})).rendering.desktop,
    );

    let found: Vec<_> = found
        .unwrap()
        .into_iter()
        .map(|one| (one.name, one.folder))
        .collect();
    let found: Vec<_> = found
        .iter()
        .map(|(name, folder)| (&**name, &**folder))
        .collect();
    assert_eq!(
        found,
        [("Till", "Till"), ("desk", "apps/desk"), ("chat", "chat")]
    );
}

#[test]
fn what_the_user_set_up_goes_before_what_is_found() {
    let worktree = worktree_with_one_commit();
    let root = worktree.path();
    write(root, "Cargo.toml", "[dependencies]\niced = \"1\"\n");
    write(root, "src/main.rs", "");
    let own = |repository: &Path| {
        let run = json!({
            "prepare": [], "start": ["python", "main.py"], "environment": {}, "keptFolders": [], "neededFolders": {}
        });
        let program = json!({ "repository": repository, "folder": "tools/paint", "run": run });
        let settings = settings(json!({ "programs": [program] }));
        find_desktop_programs(root, &Version::Worktree, &settings.rendering.desktop).unwrap()
    };

    let [own_program] = &*own(root) else {
        panic!("only the one of the user counts");
    };
    assert_eq!(own_program.name, "paint");
    assert_eq!(steps_to_open(own_program), [Step::Copying, Step::Starting]);
    let [found] = &*own(TempDir::new().unwrap().path()) else {
        panic!("a program of another repository says nothing about this one");
    };
    assert_eq!(found.folder, "");
    assert_eq!(
        steps_to_open(found),
        [Step::Copying, Step::Building, Step::Starting]
    );
}

fn write(root: &Path, file: &str, content: &str) {
    let file = root.join(file);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, content).unwrap();
}

fn settings(desktop: serde_json::Value) -> Settings {
    let folder = TempDir::new().unwrap();
    let own = json!({ "rendering": { "desktop": desktop } });
    fs::write(folder.path().join("settings.json"), own.to_string()).unwrap();
    SettingsFile::in_folder(folder.path()).read().unwrap()
}
