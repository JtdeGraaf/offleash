//! The program that is used here is this test program itself, started once more for only the last test.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use std::{env, thread};

use offleash_core::live_programs::{
    Input, LiveProgram, Moment, MouseButton, Start, Step, step_together,
};
use offleash_core::running::RunningError;
use offleash_core::running::progress::Working;
use offleash_core::spot::Spot;
use tempfile::TempDir;

const SPOT: Spot = Spot { x: 10.5, y: 20. };

#[test]
fn both_versions_take_the_same_steps() {
    let folder = TempDir::new().unwrap();
    let start = |name: &str| LiveProgram::start(program(folder.path(), name), &Working::default());
    let mut programs = [start("before").unwrap(), start("now").unwrap()];
    let press = Step {
        inputs: vec![
            Input::Move { to: SPOT },
            Input::Button {
                at: SPOT,
                button: MouseButton::Right,
                is_down: true,
                clicks: 1,
            },
            Input::Key {
                name: "right".to_owned(),
                text: String::new(),
                is_down: true,
            },
        ],
        point_at: Some(SPOT),
    };

    let mut step = |step| -> Vec<Moment> {
        let moments = step_together(&mut programs, step).into_iter();
        moments.map(Result::unwrap).collect()
    };
    let (first, second) = (step(&press), step(&Step::default()));

    let moment = |count: usize, step: &str, pointed_at: Option<&str>| Moment {
        picture: format!("{count} {step}").into_bytes(),
        pointed_at: pointed_at.map(str::to_owned),
    };
    let pressed = r#"{"inputs":[{"kind":"move","to":{"x":10.5,"y":20.0}},{"kind":"button","at":{"x":10.5,"y":20.0},"button":"right","isDown":true,"clicks":1},{"kind":"key","name":"right","text":"","isDown":true}],"pointAt":{"x":10.5,"y":20.0}}"#;
    let nothing = r#"{"inputs":[],"pointAt":null}"#;
    assert_eq!(first, vec![moment(1, pressed, Some("Menu/Play")); 2]);
    assert_eq!(second, vec![moment(2, nothing, None); 2]);
}

#[test]
fn the_reader_is_told_why_a_program_stopped() {
    let folder = TempDir::new().unwrap();
    let start = |does: &str| {
        let mut start = program(folder.path(), does);
        start.command.env("OFFLEASH_TEST", does);
        LiveProgram::start(start, &Working::default())
    };

    let never_connects = start("stop").err();
    let mut programs = [start("stop later").unwrap(), start("go on").unwrap()];
    let mut moments = step_together(&mut programs, &Step::default()).into_iter();
    let later = moments.next().unwrap().err();
    assert!(moments.next().unwrap().is_ok());

    for failed in [never_connects, later] {
        assert!(
            matches!(&failed, Some(RunningError::Failed(_, why)) if why == "error: no scene"),
            "{failed:?}"
        );
    }
}

#[test]
fn a_program_that_does_not_know_the_secret_is_not_used() {
    let folder = TempDir::new().unwrap();
    let mut start = program(folder.path(), "stranger");
    start.command.env("OFFLEASH_TEST", "stranger");
    start.longest_start = Duration::from_secs(2);

    let failed = LiveProgram::start(start, &Working::default()).err();

    assert!(matches!(failed, Some(RunningError::TooSlow(name, 2)) if name == "stranger"));
}

#[test]
fn starting_stops_when_the_user_does_not_want_it_any_more() {
    let folder = TempDir::new().unwrap();
    let mut start = program(folder.path(), "stranger");
    start.command.env("OFFLEASH_TEST", "stranger");
    let working = Working::default();
    working.cancel();
    let started = Instant::now();

    let failed = LiveProgram::start(start, &working).err();

    assert!(matches!(failed, Some(RunningError::Cancelled)));
    assert!(started.elapsed() < Duration::from_secs(10));
}

fn program(folder: &Path, name: &str) -> Start {
    let mut command = Command::new(env::current_exe().unwrap());
    command.args(["--ignored", "--exact", "the_program_itself", "--nocapture"]);
    Start {
        name: name.to_owned(),
        command,
        opens_window: false,
        uses_windows: false,
        log: folder.join(format!("{name}.log")),
        longest_start: Duration::from_secs(30),
        longest_step: Duration::from_secs(10),
    }
}

/// Its picture is the number of the step with what it was asked.
#[test]
#[ignore = "only the other tests start it"]
fn the_program_itself() {
    let does = env::var("OFFLEASH_TEST").unwrap_or_default();
    let Ok(port) = env::var("OFFLEASH_PORT") else {
        return;
    };
    let stop = || -> ! {
        eprintln!("error: no scene");
        std::process::exit(1)
    };
    if does == "stop" {
        stop();
    }
    let mut line = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    if does == "stranger" {
        line.write_all(&[b'x'; 32]).unwrap();
        thread::sleep(Duration::from_secs(20));
        return;
    }
    let secret = env::var("OFFLEASH_SECRET").unwrap();
    line.write_all(secret.as_bytes()).unwrap();
    for count in 1.. {
        let mut length = [0; 4];
        if line.read_exact(&mut length).is_err() {
            return;
        }
        let mut step = vec![0; u32::from_le_bytes(length) as usize];
        line.read_exact(&mut step).unwrap();
        if does == "stop later" {
            stop();
        }
        let step = String::from_utf8(step).unwrap();
        let told = if step.contains(r#""pointAt":null"#) {
            r#"{"pointedAt":null}"#
        } else {
            r#"{"pointedAt":"Menu/Play"}"#
        };
        for message in [told, &format!("{count} {step}")] {
            let length = (message.len() as u32).to_le_bytes();
            line.write_all(&[&length, message.as_bytes()].concat())
                .unwrap();
        }
    }
}
