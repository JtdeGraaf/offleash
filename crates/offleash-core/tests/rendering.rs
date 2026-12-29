mod repository;

use std::fs;
use std::path::Path;

use offleash_core::changes::read_changes;
use offleash_core::previews::{Picture, Rendered};
use offleash_core::rendering::{Answer, RenderingError, Renderings};
use offleash_core::running::RunningError;
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::trust::Trust;
use offleash_core::version::{Compared, Version};
use serde_json::{Value, json};
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

/// Git is on every PC that runs the tests. It writes the difference between two files as if it was a picture.
#[test]
fn a_file_is_rendered_as_it_was_and_as_it_is_now() {
    let worktree = worktree_with_a_shop();
    let root = worktree.path();
    fs::write(root.join("game/shop.thing"), "new shop").unwrap();
    fs::write(root.join("game/new.thing"), "brand new").unwrap();
    fs::remove_file(root.join("game/old.thing")).unwrap();
    let settings = settings_with(renderer(&json!({ "repositoryWithProject": "game.txt" })));
    let mut renderings = Renderings::default();

    let mut render = |path| {
        let rendered = render(&mut renderings, root, path, &settings);
        let Rendered { before, now } = rendered.unwrap();
        [before, now].map(|picture| picture.map(added_line))
    };

    assert_eq!(
        render("game/shop.thing"),
        [Some("+shop"), Some("+new shop")].map(own)
    );
    assert_eq!(
        render("game/new.thing"),
        [None, Some("+brand new")].map(own)
    );
    assert_eq!(render("game/old.thing"), [Some("+old"), None].map(own));
    fs::write(root.join("game/shop.thing"), "newest shop").unwrap();
    assert_eq!(
        render("game/shop.thing"),
        [Some("+shop"), Some("+newest shop")].map(own)
    );
}

#[test]
fn the_reader_is_told_why_there_is_no_picture() {
    let worktree = worktree_with_a_shop();
    let root = worktree.path();
    fs::write(root.join("game/shop.thing"), "new").unwrap();
    let mut renderings = Renderings::default();
    let mut render = |renderer: Value| {
        let settings = settings_with(renderer);
        render(&mut renderings, root, "game/shop.thing", &settings).unwrap_err()
    };
    let with = |name: &str, value: Value| {
        let mut changed = renderer(&json!("folder"));
        changed[name] = value;
        changed
    };

    let missing = render(with("programs", json!(["not-on-this-pc"])));
    assert!(
        matches!(missing, RenderingError::Running(RunningError::NotInstalled(name)) if name == "test")
    );
    let homeless = render(with(
        "copies",
        json!({ "repositoryWithProject": "none.txt" }),
    ));
    assert!(matches!(homeless, RenderingError::NoProject(name) if name == "none.txt"));
    // Also the second time, because it was never prepared.
    for _ in 0..2 {
        let not_prepared = render(with("prepare", json!(["not-a-command"])));
        assert!(matches!(
            not_prepared,
            RenderingError::Running(RunningError::Failed(..))
        ));
    }
    let stop = "alias.stop=!f() { printf 'warning,old\\nerror,%s,first\\nerror,Main.cs,second\\n' \"$2\" > \"$1/issues.csv\"; exit 1; }; f";
    let mut explained = with(
        "prepare",
        json!(["-c", stop, "stop", "{emptyFolder}", "{file}"]),
    );
    explained["errorsIn"] = json!("{emptyFolder}/*.csv");
    let RenderingError::Running(RunningError::Failed(_, said)) = render(explained) else {
        panic!("it was prepared");
    };
    assert_eq!(said, "error,shop.thing,first");
    let failed = render(with("arguments", json!(["not-a-command"])));
    assert!(matches!(
        failed,
        RenderingError::Running(RunningError::Failed(..))
    ));
    let empty = render(with("arguments", json!(["--version"])));
    assert!(
        matches!(empty, RenderingError::Running(RunningError::Failed(_, said)) if said.starts_with("git version"))
    );
}

#[test]
fn a_program_gets_the_code_beside_the_project_and_an_empty_place_to_save() {
    let worktree = worktree_with_a_shop();
    let root = worktree.path();
    fs::write(root.join("game/shop.thing"), "new").unwrap();
    let mut renderer = renderer(&json!({ "repositoryWithProject": "game.txt" }));
    // Tells what is there, and then saves something.
    let look = "alias.look=!f() { echo $(cat ../beside.txt; ls \"$SAVED\") > \"$1\"; touch \"$SAVED/save\"; }; f";
    renderer["arguments"] = json!(["-c", look, "look", "{picture}"]);
    renderer["environment"] = json!({ "SAVED": "{emptyFolder}" });
    let settings = settings_with(renderer);
    let mut renderings = Renderings::default();

    let rendered = render(&mut renderings, root, "game/shop.thing", &settings).unwrap();

    let text = |picture: Option<Picture>| String::from_utf8(picture.unwrap().content).unwrap();
    assert_eq!(text(rendered.before).trim(), "");
    assert_eq!(text(rendered.now).trim(), "beside");
}

#[test]
fn nothing_is_opened_before_the_user_says_yes() {
    let worktree = worktree_with_a_shop();
    let root = worktree.path();
    fs::write(root.join("game/shop.thing"), "new").unwrap();
    // It would fail when it was asked.
    let mut never = renderer(&json!("folder"));
    never["arguments"] = json!(["not-a-command"]);
    let settings = settings_with(never);
    let mut renderings = Renderings::default();

    for allowed in [None, Some(Trust::WorkOfOthers)] {
        let answer = ask(&mut renderings, root, "game/shop.thing", &settings, allowed);
        assert!(matches!(answer, Ok(Answer::NeedsTrust(Trust::NotGiven))));
    }
    let answer = ask(&mut renderings, root, "beside.txt", &settings, None);
    assert!(matches!(answer, Ok(Answer::NoRenderer)));
}

#[test]
fn each_version_of_the_code_tells_which_program_it_needs() {
    let worktree = worktree_with_a_shop();
    let root = worktree.path();
    fs::write(root.join("game/game.txt"), "needs: 1.0").unwrap();
    fs::write(root.join("game/shop.thing"), "new").unwrap();
    let settings = |answer_has: &str| {
        let mut renderer = renderer(&json!({ "repositoryWithProject": "game.txt" }));
        renderer["versions"] = json!({
            "ask": ["--version"],
            "written": [{ "file": "*.txt", "after": "needs:", "answerHas": answer_has }]
        });
        settings_with(renderer)
    };
    let mut renderings = Renderings::default();
    let mut ask = |answer_has| {
        ask(
            &mut renderings,
            root,
            "game/shop.thing",
            &settings(answer_has),
            Some(Trust::NotGiven),
        )
    };
    let rendered = |answer| match answer {
        Ok(Answer::Rendered(rendered)) => rendered,
        _ => panic!("there is no picture"),
    };

    let made = rendered(ask("git version"));
    assert_eq!(made.versions.before, None);
    let now = made.versions.now.unwrap();
    assert_eq!(now.needed.to_string(), "1.0");
    assert!(!now.is_as_needed());

    // The other version still has its picture.
    let made = rendered(ask("mono"));
    assert!(made.pictures.before.is_some());
    assert!(matches!(
        made.problems.now,
        Some(RenderingError::Running(RunningError::OtherKind { kind, .. })) if kind == "mono"
    ));
    fs::write(root.join("game/game.txt"), "needs: 99.0").unwrap();
    let made = rendered(ask(""));
    assert!(made.pictures.before.is_some());
    assert!(matches!(
        made.problems.now,
        Some(RenderingError::Running(RunningError::TooOld { needed, .. })) if needed.to_string() == "99.0"
    ));
}

fn worktree_with_a_shop() -> TempDir {
    let worktree = worktree_with_one_commit();
    let root = worktree.path();
    fs::create_dir(root.join("game")).unwrap();
    for (name, text) in [
        ("game.txt", "game"),
        ("shop.thing", "shop"),
        ("old.thing", "old"),
    ] {
        fs::write(root.join("game").join(name), text).unwrap();
    }
    commit(root);
    run_git(root, &["switch", "--quiet", "--create", "work"]);
    fs::write(root.join("beside.txt"), "beside").unwrap();
    worktree
}

fn renderer(copies: &Value) -> Value {
    // An alias, because git itself stops with 1 when files differ.
    let compare =
        "alias.render=!f() { git diff --no-index --output=\"$1\" /dev/null \"$2\" || true; }; f";
    json!({
        "isOn": true,
        "programs": ["git"],
        "files": ["*.thing"],
        "copies": copies,
        "leaveOut": [],
        "prepare": ["--version"],
        "arguments": ["-c", compare, "render", "{picture}", "{file}"],
        "environment": {},
    })
}

fn settings_with(renderer: Value) -> Settings {
    let data = TempDir::new().unwrap();
    let own = json!({ "rendering": { "renderers": { "test": renderer } } });
    fs::write(data.path().join("settings.json"), own.to_string()).unwrap();
    SettingsFile::in_folder(data.path()).read().unwrap()
}

/// With a yes from the user.
fn render(
    renderings: &mut Renderings,
    root: &Path,
    path: &str,
    settings: &Settings,
) -> Result<Rendered, RenderingError> {
    match ask(renderings, root, path, settings, Some(Trust::NotGiven))? {
        Answer::Rendered(rendered) => Ok(rendered.pictures),
        _ => panic!("{path} was not rendered"),
    }
}

fn ask(
    renderings: &mut Renderings,
    root: &Path,
    path: &str,
    settings: &Settings,
    allowed: Option<Trust>,
) -> Result<Answer, RenderingError> {
    let data = TempDir::new().unwrap();
    let version = Version::Worktree;
    let code = Compared {
        root,
        version: &version,
        base: "main",
    };
    let changes = read_changes(root, &version, "main", settings).unwrap();
    let change = changes.iter().find(|change| change.path == path).unwrap();
    renderings.render(code, data.path(), change, &settings.rendering, allowed)
}

fn added_line(picture: Picture) -> String {
    let text = String::from_utf8(picture.content).unwrap();
    let mut lines = text.lines().filter(|line| line.starts_with('+'));
    lines
        .find(|line| !line.starts_with("+++"))
        .unwrap()
        .to_owned()
}

fn own(text: Option<&str>) -> Option<String> {
    text.map(str::to_owned)
}
