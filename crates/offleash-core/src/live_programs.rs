//! A program that the user can use in more than one version at once, such as a game. A short script inside of it talks to
//! Offleash. What kind of program it is makes no difference here.
//!
//! Everything goes in steps. Offleash sends what the user did, the program goes on a little, and sends how it looks then.
//! So all versions show the same moment, however fast each of them is.
//!
//! The script connects to `OFFLEASH_PORT` on this PC, and first sends `OFFLEASH_SECRET`. Every message starts with its
//! length, as four bytes with the lowest first. A step is JSON, and is answered with JSON and then a JPEG.

use std::hash::{BuildHasher as _, RandomState};
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::platform::{Family, out_of_sight};
use crate::running::progress::{Log, Working};
use crate::running::{RunningError, failed, show_command};
use crate::spot::Spot;

const TIME_BETWEEN_TRIES: Duration = Duration::from_millis(20);
/// For another program on this PC that connects and says nothing.
const LONGEST_SECRET: Duration = Duration::from_secs(1);
/// More than any picture of a screen, so a wrong length can't fill the memory.
const LARGEST_MESSAGE: u32 = 100_000_000;

/// A program that is ready to start.
pub struct Start {
    /// What the user calls it.
    pub name: String,
    pub command: Command,
    /// Its window then never comes on screen.
    pub opens_window: bool,
    /// Where it writes what it says.
    pub log: PathBuf,
    /// Until its script connects.
    pub longest_start: Duration,
    pub longest_step: Duration,
}

/// It stops when this is gone.
pub struct LiveProgram {
    name: String,
    log: PathBuf,
    /// Where its own words start in the log.
    log_start: u64,
    line: TcpStream,
    _family: Family,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// What the user does with a program. Places are in pixels of its picture. Keys are named as in GPUI, such as `right` and
/// `a`, with `shift`, `ctrl` and `alt` as keys of their own.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Input {
    Move {
        to: Spot,
    },
    Button {
        at: Spot,
        button: MouseButton,
        is_down: bool,
        /// Right after each other, from one.
        clicks: usize,
    },
    /// How far, to the right and down.
    Scroll {
        at: Spot,
        right: f32,
        down: f32,
    },
    Key {
        name: String,
        /// What it types. Empty for a key such as `right`.
        text: String,
        is_down: bool,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub inputs: Vec<Input>,
    /// Null unless someone wants to know what is there.
    pub point_at: Option<Spot>,
}

/// How a program looks after a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    /// A JPEG.
    pub picture: Vec<u8>,
    /// What the program calls the thing that was pointed at.
    pub pointed_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Told {
    pointed_at: Option<String>,
}

impl LiveProgram {
    /// Waits until its script connects, or until the user doesn't want it any more.
    pub fn start(start: Start, working: &Working) -> Result<Self, RunningError> {
        let Start {
            name,
            mut command,
            opens_window,
            log,
            longest_start,
            longest_step,
        } = start;
        let wrong = |error: io::Error| failed(&name, &error.to_string());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(wrong)?;
        listener.set_nonblocking(true).map_err(wrong)?;
        let port = listener.local_addr().map_err(wrong)?.port();
        let secret = make_secret();
        command
            .env("OFFLEASH_PORT", port.to_string())
            .env("OFFLEASH_SECRET", &secret);

        let (said, log_start) = Log(&log).start(&show_command(&command)).map_err(wrong)?;
        if opens_window {
            command = out_of_sight(command).map_err(wrong)?;
        }
        command
            .stdout(said.try_clone().map_err(wrong)?)
            .stderr(said);
        let (mut first, family) = Family::start(&mut command).map_err(wrong)?;

        let started = Instant::now();
        while started.elapsed() < longest_start {
            if let Ok((line, _)) = listener.accept()
                && knows_secret(&line, &secret).unwrap_or_default()
            {
                // Each step is one small message, which has to go at once.
                line.set_nodelay(true).map_err(wrong)?;
                line.set_read_timeout(Some(longest_step)).map_err(wrong)?;
                line.set_write_timeout(Some(longest_step)).map_err(wrong)?;
                return Ok(Self {
                    name,
                    log,
                    log_start,
                    line,
                    _family: family,
                });
            }
            if !matches!(first.try_wait(), Ok(None)) {
                return Err(failed(&name, &Log(&log).read_from(log_start)));
            }
            working.check()?;
            thread::sleep(TIME_BETWEEN_TRIES);
        }
        Err(RunningError::TooSlow(name, longest_start.as_secs()))
    }

    fn send(&mut self, step: &str) -> Result<(), RunningError> {
        write_message(&mut self.line, step.as_bytes()).map_err(|error| self.explain(&error))
    }

    fn receive(&mut self) -> Result<Moment, RunningError> {
        let mut read = || {
            let told: Told = serde_json::from_slice(&read_message(&mut self.line)?)?;
            Ok(Moment {
                picture: read_message(&mut self.line)?,
                pointed_at: told.pointed_at,
            })
        };
        read().map_err(|error| self.explain(&error))
    }

    /// A program that stopped often said why.
    fn explain(&self, error: &io::Error) -> RunningError {
        let said = Log(&self.log).read_from(self.log_start);
        if said.trim().is_empty() {
            return failed(&self.name, &error.to_string());
        }
        failed(&self.name, &said)
    }
}

/// All of them do the same step at the same time. One that fails doesn't stop the others.
pub fn step_together<'a>(
    programs: impl IntoIterator<Item = &'a mut LiveProgram>,
    step: &Step,
) -> Vec<Result<Moment, RunningError>> {
    let step = serde_json::to_string(step).expect("a step only has text and numbers");
    let programs = programs.into_iter().map(|program| {
        let sent = program.send(&step);
        (program, sent)
    });
    // All of them are at work before the first one is waited for.
    let programs: Vec<_> = programs.collect();
    let moments = programs
        .into_iter()
        .map(|(program, sent)| sent.and_then(|()| program.receive()));
    moments.collect()
}

/// Each `RandomState` starts from numbers of the system that nobody can guess.
fn make_secret() -> String {
    let number = || RandomState::new().hash_one(());
    format!("{:016x}{:016x}", number(), number())
}

/// Any program on this PC can connect.
fn knows_secret(line: &TcpStream, secret: &str) -> io::Result<bool> {
    line.set_nonblocking(false)?;
    line.set_read_timeout(Some(LONGEST_SECRET))?;
    let mut said = vec![0; secret.len()];
    let mut line = line;
    line.read_exact(&mut said)?;
    Ok(said == secret.as_bytes())
}

fn write_message(line: &mut TcpStream, message: &[u8]) -> io::Result<()> {
    let length = u32::try_from(message.len()).map_err(io::Error::other)?;
    line.write_all(&[&length.to_le_bytes(), message].concat())
}

fn read_message(line: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    line.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if length > LARGEST_MESSAGE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut message = vec![0; length as usize];
    line.read_exact(&mut message)?;
    Ok(message)
}
