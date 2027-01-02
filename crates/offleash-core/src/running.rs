//! Runs programs from the settings on the code of the user, and tells why that failed. They only get a copy of the code.

pub mod copies;
pub mod programs;
pub mod progress;
pub mod server;
pub mod versions;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{io, thread};

use thiserror::Error;

use crate::git::GitError;
use crate::platform::{Family, add_arguments};
use crate::program::{ProgramError, hidden_command, take_answer_within};
use crate::running::copies::CopyError;
use crate::running::progress::{Log, Working};
use crate::running::versions::ProgramVersion;
use crate::trust::TrustError;

const LONGEST_STOP: Duration = Duration::from_secs(10);
const TIME_BETWEEN_TRIES: Duration = Duration::from_millis(50);

#[derive(Debug, Error)]
pub enum RunningError {
    #[error(transparent)]
    Trust(#[from] TrustError),
    #[error("{0} was not found on this PC")]
    NotInstalled(String),
    #[error("the project needs {name} {needed}, and the newest on this PC is {newest}")]
    TooOld {
        name: String,
        needed: ProgramVersion,
        newest: ProgramVersion,
    },
    #[error("the project needs {name} {needed} with {kind} in its version, and this PC has none")]
    OtherKind {
        name: String,
        needed: ProgramVersion,
        kind: String,
    },
    #[error(transparent)]
    Copy(#[from] CopyError),
    #[error("the folder for it could not be made: {0}")]
    Folder(#[source] io::Error),
    #[error("{0} failed: {1}")]
    Failed(String, String),
    /// Another one can still work.
    #[error("{0} could not be used: {1}")]
    NotUsable(String, String),
    #[error("{0} was not ready after {1} seconds")]
    TooSlow(String, u64),
    /// Such as after another review took it over.
    #[error("it does not run any more")]
    NotRunning,
    #[error("another review uses it")]
    InUse,
    #[error("the repository has no folder {0}")]
    NoFolder(String),
    #[error("it was stopped")]
    Cancelled,
}

impl From<GitError> for RunningError {
    fn from(error: GitError) -> Self {
        Self::Copy(error.into())
    }
}

/// What is filled in for a program, such as `{picture}`.
pub type Values = Vec<(&'static str, String)>;

pub fn fill_in(text: &str, values: &Values) -> String {
    let mut filled = text.to_owned();
    for (name, value) in values {
        filled = filled.replace(name, value);
    }
    filled
}

pub fn make_command(
    program: &Path,
    arguments: &[String],
    environment: &BTreeMap<String, String>,
    values: &Values,
) -> Command {
    let mut command = hidden_command(program);
    let filled = |(name, text): (_, &String)| (name, fill_in(text, values));
    add_arguments(
        &mut command,
        arguments.iter().map(|text| fill_in(text, values)),
    );
    command
        .envs(environment.iter().map(filled))
        .stdin(Stdio::null());
    command
}

/// What the program says. `name` is what the user calls it.
pub fn run(name: &str, mut command: Command, longest: Duration) -> Result<String, RunningError> {
    // Many only start another program, which has to stop too when it takes too long.
    let (running, _family) = Family::start(command.stdout(Stdio::piped()).stderr(Stdio::piped()))
        .map_err(|error| failed(name, &error.to_string()))?;
    match take_answer_within(running, longest) {
        Ok(said) => Ok(String::from_utf8_lossy(&said).into_owned()),
        Err(ProgramError::NoAnswer(seconds)) => {
            Err(RunningError::TooSlow(name.to_owned(), seconds))
        }
        Err(ProgramError::NotStarted(error)) => Err(failed(name, &error.to_string())),
        Err(ProgramError::Failed(reason)) => Err(failed(name, &reason)),
    }
}

/// The same for a slow program of the user, which writes what it says in the log. It stops when the user doesn't want it
/// any more.
pub fn run_and_log(
    name: &str,
    mut command: Command,
    log: Log,
    longest: Duration,
    working: &Working,
) -> Result<(), RunningError> {
    let wrong = |error: io::Error| failed(name, &error.to_string());
    let (said, start) = log.start(&show_command(&command)).map_err(wrong)?;
    let copy = said.try_clone().map_err(wrong)?;
    let started = Instant::now();
    let (mut first, _family) = Family::start(command.stdout(copy).stderr(said)).map_err(wrong)?;
    loop {
        match first.try_wait().map_err(wrong)? {
            Some(status) if status.success() => return Ok(()),
            Some(_) => return Err(failed(name, &log.read_from(start))),
            None if started.elapsed() >= longest => {
                return Err(RunningError::TooSlow(name.to_owned(), longest.as_secs()));
            }
            None => working.check()?,
        }
        thread::sleep(TIME_BETWEEN_TRIES);
    }
}

/// As the user would type it. Its environment stays out, because that can have secrets.
pub(crate) fn show_command(command: &Command) -> String {
    let words = [command.get_program()]
        .into_iter()
        .chain(command.get_args());
    let words: Vec<_> = words.map(|word| word.to_string_lossy()).collect();
    words.join(" ")
}

/// For deleting what a program used. After it was stopped, it can hold on to its files for a moment.
pub fn delete_after_stop(mut delete: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let started = Instant::now();
    loop {
        match delete() {
            Err(_) if started.elapsed() < LONGEST_STOP => thread::sleep(TIME_BETWEEN_TRIES),
            deleted => return deleted,
        }
    }
}

/// Programs say a lot. The last error tells why they stopped, and otherwise the last line. How many there were tells nothing.
pub fn failed(name: &str, said: &str) -> RunningError {
    let mut lines = said.lines().rev().filter(|line| !line.trim().is_empty());
    let last = lines.clone().next();
    let error = lines.find(|line| {
        let line = line.to_lowercase();
        line.contains("exception:") || line.contains("error") && !line.contains("error(s)")
    });
    let reason = error.or(last).unwrap_or_default().trim().to_owned();
    RunningError::Failed(name.to_owned(), reason)
}
