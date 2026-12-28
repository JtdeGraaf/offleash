//! The program that is used here is this test program itself, started once more for only the last test.

mod repository;

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::path::Path;
use std::{env, fs};

use offleash_core::changes::read_changes;
use offleash_core::live_programs::{Input, Step};
use offleash_core::rendering::RenderingError;
use offleash_core::rendering::live::{LiveAnswer, LiveFile, LiveMoment};
use offleash_core::running::RunningError;
use offleash_core::running::progress::{Sides, Working};
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::trust::Trust;
use offleash_core::version::{Compared, Version};
use serde_json::json;
use tempfile::TempDir;

use repository::{commit, worktree_with_one_commit};

#[test]
fn both_versions_do_the_same_with_their_own_code() {
    let worktree = worktree_with_a_game();
    let root = worktree.path();
    fs::write(root.join("game/level.thing"), "new level").unwrap();
    let mut file = opened(root, "game/level.thing");
    let press = Step {
        inputs: vec![Input::Key {
            name: "right".to_owned(),
            text: String::new(),
            is_down: true,
        }],
        point_at: None,
    };

    let first = file.step(&press);
    let second = file.step(&Step::default());

    let [before, now] = pictures(first);
    let pressed = "1 inputs, own settings\\n\\nadded script";
    assert_eq!(before.unwrap(), format!("old level, {pressed}"));
    assert_eq!(now.unwrap(), format!("new level, {pressed}"));
    let [before, now] = pictures(second);
    assert!(before.unwrap().starts_with("old level, 0 inputs"));
    assert!(now.unwrap().starts_with("new level, 0 inputs"));
}

#[test]
fn a_new_file_is_only_there_now() {
    let worktree = worktree_with_a_game();
    let root = worktree.path();
    fs::write(root.join("game/bonus.thing"), "bonus").unwrap();
    let mut file = opened(root, "game/bonus.thing");

    let [before, now] = pictures(file.step(&Step::default()));

    assert_eq!(before, None);
    assert!(now.unwrap().starts_with("bonus, "));
    let logs = file.logs().read();
    assert_eq!(logs.before, None);
    assert!(logs.now.unwrap().contains("playing bonus"));
}

#[test]
fn a_version_that_fails_tells_why_once_and_the_other_goes_on() {
    let worktree = worktree_with_a_game();
    let root = worktree.path();
    fs::write(root.join("game/level.thing"), "broken").unwrap();
    let mut file = opened(root, "game/level.thing");

    let first = file.step(&Step::default());
    let second = file.step(&Step::default());

    assert!(
        matches!(&first.now, Some(Err(RenderingError::Running(RunningError::Failed(_, why)))) if why == "error: no level"),
    );
    assert!(second.now.is_none());
    for before in [first.before, second.before] {
        assert!(before.unwrap().is_ok());
    }
}

#[test]
fn nothing_is_opened_before_the_user_says_yes() {
    let worktree = worktree_with_a_game();
    let root = worktree.path();
    fs::write(root.join("game/level.thing"), "new level").unwrap();

    let answer = open(root, "game/level.thing", None, &Working::default());

    assert!(matches!(
        answer,
        Ok(LiveAnswer::NeedsTrust(Trust::NotGiven))
    ));
}

#[test]
fn opening_stops_when_the_user_does_not_want_it_any_more() {
    let worktree = worktree_with_a_game();
    let root = worktree.path();
    fs::write(root.join("game/level.thing"), "new level").unwrap();
    let working = Working::default();
    working.cancel();

    let answer = open(root, "game/level.thing", Some(Trust::NotGiven), &working);

    assert!(matches!(
        answer,
        Err(RenderingError::Running(RunningError::Cancelled))
    ));
}

fn worktree_with_a_game() -> TempDir {
    let worktree = worktree_with_one_commit();
    let game = worktree.path().join("game");
    fs::create_dir(&game).unwrap();
    fs::write(game.join("game.txt"), "").unwrap();
    fs::write(game.join("level.thing"), "old level").unwrap();
    // The project has one of its own.
    fs::write(game.join("settings.txt"), "own settings\n").unwrap();
    fs::write(game.join("script.txt"), "added script").unwrap();
    commit(worktree.path());
    worktree
}

fn settings() -> Settings {
    let renderer = json!({
        "isOn": true,
        "programs": [env::current_exe().unwrap()],
        "files": ["*.thing"],
        "copies": { "repositoryWithProject": "game.txt" },
        "leaveOut": [],
        "prepare": [],
        "arguments": [],
        "environment": { "OFFLEASH_TEST": "{fileInProject}" },
        "live": {
            "arguments": ["--ignored", "--exact", "the_program_itself", "--nocapture"],
            "addedFiles": [{ "from": "{work}/code/game/script.txt", "to": "settings.txt" }],
            "stepsPerSecond": 60,
            "longestStepSeconds": 10,
            "shownLogLines": 12
        }
    });
    let folder = TempDir::new().unwrap();
    let own = json!({ "rendering": { "renderers": { "test": renderer } } });
    fs::write(folder.path().join("settings.json"), own.to_string()).unwrap();
    SettingsFile::in_folder(folder.path()).read().unwrap()
}

fn open(
    root: &Path,
    path: &str,
    allowed: Option<Trust>,
    working: &Working,
) -> Result<LiveAnswer, RenderingError> {
    let data = TempDir::new().unwrap();
    let (settings, version) = (settings(), Version::Worktree);
    let code = Compared {
        root,
        version: &version,
        base: "main",
    };
    let changes = read_changes(root, &version, "main", &settings).unwrap();
    let change = changes.iter().find(|change| change.path == path).unwrap();
    LiveFile::open(
        code,
        data.path(),
        change,
        &settings.rendering,
        allowed,
        working,
    )
}

fn opened(root: &Path, path: &str) -> Box<LiveFile> {
    match open(root, path, Some(Trust::NotGiven), &Working::default()) {
        Ok(LiveAnswer::Opened(file)) => file,
        Ok(_) => panic!("it was not opened"),
        Err(error) => panic!("{error}"),
    }
}

fn pictures(moments: Sides<LiveMoment>) -> [Option<String>; 2] {
    [moments.before, moments.now].map(|moment| {
        let picture = moment?.unwrap().picture;
        Some(String::from_utf8(picture).unwrap())
    })
}

/// Its picture is what is in the file, how much the user did, and what is in the settings.
#[test]
#[ignore = "only the other tests start it"]
fn the_program_itself() {
    let (Ok(port), Ok(file)) = (env::var("OFFLEASH_PORT"), env::var("OFFLEASH_TEST")) else {
        return;
    };
    let level = fs::read_to_string(file).unwrap();
    if level == "broken" {
        eprintln!("error: no level");
        std::process::exit(1);
    }
    println!("playing {level}");
    let settings = fs::read_to_string("settings.txt").unwrap();
    let mut line = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    let secret = env::var("OFFLEASH_SECRET").unwrap();
    line.write_all(secret.as_bytes()).unwrap();
    loop {
        let mut length = [0; 4];
        if line.read_exact(&mut length).is_err() {
            return;
        }
        let mut step = vec![0; u32::from_le_bytes(length) as usize];
        line.read_exact(&mut step).unwrap();
        let step: serde_json::Value = serde_json::from_slice(&step).unwrap();
        let count = step["inputs"].as_array().unwrap().len();
        let picture = format!("{level}, {count} inputs, {}", settings.escape_debug());
        for message in [r#"{"pointedAt":null}"#, &picture] {
            line.write_all(&(message.len() as u32).to_le_bytes())
                .unwrap();
            line.write_all(message.as_bytes()).unwrap();
        }
    }
}
