//! Runs other programs in the background.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
use std::{env, thread};

use crate::screen_thread::expect_slow_work_allowed;

/// Without this Windows opens a console for every command, because the app has none itself.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    command
}

/// In the folders of `PATH`, never in the folder Offleash was started in. A full path is used as it is.
pub(crate) fn find_program(name: &str) -> Option<PathBuf> {
    if Path::new(name).is_absolute() {
        return Some(PathBuf::from(name)).filter(|program| program.is_file());
    }
    let folders = env::var_os("PATH")?;
    env::split_paths(&folders)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(name))
        .find(|program| program.is_file())
}

/// What a program prints, when it was started with both of its outputs piped.
pub(crate) fn take_answer(mut running: Child) -> Result<Vec<u8>, ProgramError> {
    let answer = read_aside(running.stdout.take());
    let reason = read_aside(running.stderr.take());
    let Ok(answer) = answer.recv_timeout(LONGEST_WAIT) else {
        // Such as a folder on a network drive that is gone. It can have stopped by itself just now.
        let _ = running.kill();
        return Err(ProgramError::NoAnswer(LONGEST_WAIT.as_secs()));
    };
    let status = running.wait().map_err(ProgramError::NotStarted)?;
    if !status.success() {
        let reason = reason.recv_timeout(LONGEST_WAIT).unwrap_or_default();
        let reason = String::from_utf8_lossy(&reason).trim().to_owned();
        return Err(ProgramError::Failed(reason));
    }

    Ok(answer)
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
