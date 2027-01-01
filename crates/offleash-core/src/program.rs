//! Runs other programs in the background.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
use std::{env, thread};

use crate::platform::{file_names, hide_console, is_program, system_folder};
use crate::screen_thread::expect_slow_work_allowed;

/// Even the whole history of a large repository takes less.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

pub(crate) enum ProgramError {
    NotStarted(io::Error),
    /// With what the program says about it.
    Failed(String),
    /// After this many seconds.
    NoAnswer(u64),
}

pub(crate) fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    expect_slow_work_allowed();
    let mut command = Command::new(program);
    hide_console(&mut command);
    command
}

/// In the folders of `PATH`, never in the folder Offleash was started in. A full path is used as it is.
pub(crate) fn find_program(name: &str) -> Option<PathBuf> {
    if Path::new(name).is_absolute() {
        return Some(PathBuf::from(name)).filter(|program| is_program(program));
    }
    let folders = env::var_os("PATH")?;
    let names = file_names(name);
    env::split_paths(&folders)
        .filter(|folder| folder.is_absolute())
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .find(|program| is_program(program))
}

/// One that comes with the system, and not another one with the same name.
pub(crate) fn find_system_program(name: &str) -> Option<PathBuf> {
    let Some(folder) = system_folder() else {
        return find_program(name);
    };
    let programs = file_names(name).into_iter().map(|name| folder.join(name));
    programs.into_iter().find(|program| is_program(program))
}

/// How a program ended, for one that also explains itself when it fails.
pub(crate) struct Finished {
    pub is_success: bool,
    pub answer: Vec<u8>,
    /// What it says about what went wrong.
    pub reason: String,
}

/// What a program prints, when it was started with both of its outputs piped.
pub(crate) fn take_answer(running: Child) -> Result<Vec<u8>, ProgramError> {
    take_answer_within(running, LONGEST_WAIT)
}

pub(crate) fn take_answer_within(
    running: Child,
    longest_wait: Duration,
) -> Result<Vec<u8>, ProgramError> {
    let finished = take_all_within(running, longest_wait)?;
    if finished.is_success {
        Ok(finished.answer)
    } else {
        Err(ProgramError::Failed(finished.reason))
    }
}

/// Never gives back that it failed as an error.
pub(crate) fn take_all(running: Child) -> Result<Finished, ProgramError> {
    take_all_within(running, LONGEST_WAIT)
}

fn take_all_within(mut running: Child, longest_wait: Duration) -> Result<Finished, ProgramError> {
    let answer = read_aside(running.stdout.take());
    let reason = read_aside(running.stderr.take());
    let Ok(answer) = answer.recv_timeout(longest_wait) else {
        // Such as a folder on a network drive that is gone. It can have stopped by itself just now.
        let _ = running.kill();
        return Err(ProgramError::NoAnswer(longest_wait.as_secs()));
    };
    let status = running.wait().map_err(ProgramError::NotStarted)?;
    let reason = if status.success() {
        String::new()
    } else {
        let reason = reason.recv_timeout(longest_wait).unwrap_or_default();
        String::from_utf8_lossy(&reason).trim().to_owned()
    };
    Ok(Finished {
        is_success: status.success(),
        answer,
        reason,
    })
}

/// A program writes to two pipes, and waits when one of them is full.
fn read_aside(pipe: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
    let mut pipe = pipe.expect("the output is piped");
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut text = Vec::new();
        // What was read before it failed still counts, and the program's own status says the rest.
        let _ = pipe.read_to_end(&mut text);
        // Nobody listens any more after the longest wait.
        let _ = sender.send(text);
    });
    receiver
}
