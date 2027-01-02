//! Starts the real program, which uses the window of another one on a desktop that is never on screen.
#![cfg(windows)]

use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

const PROGRAM: &str = env!("CARGO_BIN_EXE_offleash");
const FORM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/form.ps1");
const SECRET: &str = "secret";
const LONGEST_WAIT: Duration = Duration::from_secs(20);

#[test]
fn the_mouse_and_the_keys_arrive_in_a_program_without_a_script() {
    let mut form = Form::start(&[]);

    let first = form.step(&json!([]));
    assert_eq!(&first[..2], [0xFF, 0xD8], "it is a JPEG");
    form.step(&json!([button(20, 20, true), button(20, 20, false)]));
    form.step(&json!([
        key("shift", "", true),
        key("h", "H", true),
        key("h", "", false),
        key("shift", "", false),
        key("i", "i", true),
        key("i", "", false),
    ]));
    form.wait_for("typed Hi");
    form.wait_for("left shift");
    // The window gives the symbol, and no Shift. Caps Lock only shows in what is typed.
    form.step(&json!([key("!", "!", true), key("!", "", false)]));
    form.step(&json!([key("a", "A", true), key("a", "", false)]));
    form.wait_for("typed Hi!A");
    form.step(&json!([button(30, 70, true)]));
    form.step(&json!([{ "kind": "move", "to": { "x": 60, "y": 90 } }]));
    let released = form.step(&json!([button(60, 90, false)]));
    form.wait_for("up");

    let said = form.said();
    assert!(said.contains("down Left 20,20"), "{said}");
    assert!(said.contains("dragged 50,40"), "{said}");
    // A slow computer can have drawn the change already.
    if released.is_empty() {
        form.wait_for_picture();
    }
}

#[test]
fn the_frame_of_a_window_works_and_does_not_hold_on_to_the_mouse() {
    let mut form = Form::start(&["-Framed"]);
    form.step(&json!([]));

    // Its title, and then something else.
    form.step(&json!([button(150, 12, true), button(150, 12, false)]));
    form.step(&json!([button(100, 120, true), button(100, 120, false)]));
    form.wait_for("up");
    // A second window, which comes in the middle of the first one.
    let right = |is_down| {
        let mut input = button(100, 120, is_down);
        input["button"] = json!("right");
        input
    };
    form.step(&json!([right(true), right(false)]));
    form.wait_for_step("second at 75");
    form.step(&json!([button(205, 94, true), button(205, 94, false)]));
    // The menu, and the first thing in it.
    form.step(&json!([button(20, 42, true), button(20, 42, false)]));
    form.step(&json!([button(40, 66, true), button(40, 66, false)]));
    form.wait_for("chosen");
    // The cross.
    form.step(&json!([button(285, 12, true), button(285, 12, false)]));
    form.wait_for("closed");
}

#[test]
fn a_program_that_another_one_starts_is_waited_for() {
    // The first one is gone long before there is a window.
    let does = r#"/c "start "" /b powershell -NoProfile -ExecutionPolicy Bypass -File "#;
    let mut form = Form::start_with(|command| {
        command
            .arg("cmd")
            .raw_arg(format!("{does}\"{FORM}\" -Framed\""));
    });

    assert!(!form.step(&json!([])).is_empty());
    // Nothing else would stop it here, because the one that started it is gone.
    form.step(&json!([button(285, 12, true), button(285, 12, false)]));
    form.wait_for("closed");
}

#[test]
fn nothing_is_sent_while_it_looks_the_same() {
    let mut form = Form::start(&[]);
    form.step(&json!([]));

    let started = Instant::now();
    while !form.step(&json!([])).is_empty() {
        assert!(started.elapsed() < LONGEST_WAIT);
    }
}

fn button(x: i32, y: i32, is_down: bool) -> Value {
    json!({ "kind": "button", "at": { "x": x, "y": y }, "button": "left", "isDown": is_down, "clicks": 1 })
}

fn key(name: &str, text: &str, is_down: bool) -> Value {
    json!({ "kind": "key", "name": name, "text": text, "isDown": is_down })
}

struct Form {
    line: TcpStream,
    first: Child,
    log: PathBuf,
    _folder: TempDir,
}

impl Form {
    fn start(arguments: &[&str]) -> Self {
        Self::start_with(|command| {
            command
                .args(["powershell", "-NoProfile"])
                .args(["-ExecutionPolicy", "Bypass", "-File", FORM])
                .args(arguments);
        })
    }

    fn start_with(add_program: impl Fn(&mut Command)) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let folder = TempDir::new().unwrap();
        let log = folder.path().join("said.log");
        let mut first = Command::new(PROGRAM);
        first.args(["out-of-sight", PROGRAM, "use-windows"]);
        add_program(&mut first);
        let first = first
            .env(
                "OFFLEASH_PORT",
                listener.local_addr().unwrap().port().to_string(),
            )
            .env("OFFLEASH_SECRET", SECRET)
            .stdout(File::create(&log).unwrap())
            .spawn()
            .unwrap();
        let (mut line, _) = listener.accept().unwrap();
        line.set_read_timeout(Some(LONGEST_WAIT)).unwrap();
        let mut secret = [0; SECRET.len()];
        line.read_exact(&mut secret).unwrap();
        assert_eq!(secret, SECRET.as_bytes());
        Self {
            line,
            first,
            log,
            _folder: folder,
        }
    }

    /// Gives the picture.
    fn step(&mut self, inputs: &Value) -> Vec<u8> {
        let step = json!({ "inputs": inputs, "pointAt": null }).to_string();
        self.line
            .write_all(&(step.len() as u32).to_le_bytes())
            .unwrap();
        self.line.write_all(step.as_bytes()).unwrap();
        let mut read = || {
            let mut length = [0; 4];
            self.line.read_exact(&mut length).unwrap();
            let mut message = vec![0; u32::from_le_bytes(length) as usize];
            self.line.read_exact(&mut message).unwrap();
            message
        };
        assert_eq!(read(), br#"{"pointedAt":null}"#);
        read()
    }

    fn said(&self) -> String {
        fs::read_to_string(Path::new(&self.log)).unwrap()
    }

    fn wait_for(&self, line: &str) {
        let started = Instant::now();
        while !self.said().lines().any(|said| said == line) {
            assert!(started.elapsed() < LONGEST_WAIT, "{}", self.said());
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// For what only happens when somebody looks.
    fn wait_for_step(&mut self, line: &str) {
        let started = Instant::now();
        while !self.said().lines().any(|said| said == line) {
            assert!(started.elapsed() < LONGEST_WAIT, "{}", self.said());
            self.step(&json!([]));
        }
    }

    /// Of how it looks after something changed.
    fn wait_for_picture(&mut self) {
        let started = Instant::now();
        while self.step(&json!([])).is_empty() {
            assert!(started.elapsed() < LONGEST_WAIT);
        }
    }
}

impl Drop for Form {
    /// Its window is gone with the program that uses it only when both are stopped.
    fn drop(&mut self) {
        let id = self.first.id().to_string();
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &id])
            .output();
        let _ = self.first.wait();
    }
}
