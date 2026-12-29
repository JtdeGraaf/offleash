//! Starts the real program, which starts another one on a desktop that is never on screen.
#![cfg(windows)]

use std::process::Command;

const PROGRAM: &str = env!("CARGO_BIN_EXE_offleash");
const OUT_OF_SIGHT: &str = "out-of-sight";

/// Git is on every PC that runs the tests.
#[test]
fn a_program_out_of_sight_gets_and_gives_the_same_as_any_other() {
    let script = r#"alias.try=!f() { echo "$1 $OWN"; echo wrong >&2; exit 3; }; f"#;
    let arguments = ["-c", script, "try", r#"two "words""#];
    let start = |command: &mut Command| {
        let ended = command.args(arguments).env("OWN", "é").output().unwrap();
        let text = |said| String::from_utf8(said).unwrap();
        (ended.status.code(), text(ended.stdout), text(ended.stderr))
    };

    let out_of_sight = start(Command::new(PROGRAM).args([OUT_OF_SIGHT, "git"]));

    assert_eq!(
        out_of_sight,
        (
            Some(3),
            "two \"words\" é\n".to_owned(),
            "wrong\n".to_owned()
        )
    );
    assert_eq!(out_of_sight, start(&mut Command::new("git")));
}

#[test]
fn a_program_that_is_not_there_is_told() {
    let ended = Command::new(PROGRAM)
        .args([OUT_OF_SIGHT, "not-on-this-pc"])
        .output()
        .unwrap();

    assert_eq!(ended.status.code(), Some(1));
    assert!(!ended.stderr.is_empty());
}
