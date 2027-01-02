//! Starts the real program, which uses the window of another one on a desktop that is never on screen.
#![cfg(windows)]

use std::fs::File;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use serde_json::json;
use tempfile::TempDir;

const PROGRAM: &str = env!("CARGO_BIN_EXE_offleash");
const FORM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/form.ps1");
const SECRET: &str = "secret";
const LONGEST_WAIT: Duration = Duration::from_secs(20);

#[test]
fn nothing_is_sent_while_it_looks_the_same() {
    let mut form = Form::start();
    let first = form.step();
    assert_eq!(&first[..2], [0xFF, 0xD8], "it is a JPEG");

    let started = Instant::now();
    while !form.step().is_empty() {
        assert!(started.elapsed() < LONGEST_WAIT);
    }
}

struct Form {
    line: TcpStream,
    first: Child,
    _folder: TempDir,
}

impl Form {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let folder = TempDir::new().unwrap();
        let log = folder.path().join("said.log");
        let first = Command::new(PROGRAM)
            .args([
                "out-of-sight",
                PROGRAM,
                "use-windows",
                "powershell",
                "-NoProfile",
            ])
            .args(["-ExecutionPolicy", "Bypass", "-File", FORM])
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
            _folder: folder,
        }
    }

    /// Gives the picture.
    fn step(&mut self) -> Vec<u8> {
        let step = json!({ "inputs": [], "pointAt": null }).to_string();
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
