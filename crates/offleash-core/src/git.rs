use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use thiserror::Error;

/// Without this Windows opens a console for every git command, because the app has none itself.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Even the whole history of a large repository takes less.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Error)]
pub enum GitError {
    #[error("git could not be started: {0}")]
    NotStarted(#[source] io::Error),
    #[error("git failed: {0}")]
    Failed(String),
    #[error("git gave no answer in {0} seconds")]
    NoAnswer(u64),
    #[error("git returned text that is not UTF-8")]
    NotUtf8,
    #[error("there is no branch or commit {0}")]
    NotFound(String),
    #[error("{} is not a git worktree", .0.display())]
    NotAWorktree(PathBuf),
}

/// Runs a git command that only reads `folder` and returns what it prints.
pub fn read_git(folder: &Path, arguments: &[&str]) -> Result<String, GitError> {
    String::from_utf8(run_git(folder, arguments)?).map_err(|_| GitError::NotUtf8)
}

/// The top folder of the worktree that `folder` is in. Paths from git count from there.
pub fn find_worktree_root(folder: &Path) -> Result<PathBuf, GitError> {
    let root = read_git(folder, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(root.trim_end()))
}

/// The commit a branch is on. A tag can have the same name, and git itself would take that one.
pub(crate) fn find_commit(root: &Path, name: &str) -> Result<String, GitError> {
    let branches = [format!("refs/heads/{name}"), format!("refs/remotes/{name}")];
    let listing = read_git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)",
            &branches[0],
            &branches[1],
        ],
    )?;
    // Git also lists what is inside a folder with that name.
    let branch = listing.lines().find_map(|line| {
        let (found, commit) = line.split_once('\t')?;
        branches.iter().any(|name| name == found).then_some(commit)
    });
    if let Some(commit) = branch {
        return Ok(commit.to_owned());
    }
    let commit = format!("{name}^{{commit}}");
    read_git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &commit,
        ],
    )
    .map(|commit| commit.trim_end().to_owned())
    .map_err(|error| match error {
        GitError::Failed(_) => GitError::NotFound(name.to_owned()),
        other => other,
    })
}

pub(crate) fn run_git(folder: &Path, arguments: &[&str]) -> Result<Vec<u8>, GitError> {
    let running = git(folder, arguments)
        .stdin(Stdio::null())
        .spawn()
        .map_err(GitError::NotStarted)?;
    take_answer(running)
}

/// For a git command that reads what to do from its input.
pub(crate) fn run_git_with_input(
    folder: &Path,
    arguments: &[&str],
    input: String,
) -> Result<Vec<u8>, GitError> {
    let mut running = git(folder, arguments)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(GitError::NotStarted)?;
    let mut stdin = running.stdin.take().expect("the input is piped");
    // Git answers while it reads, so writing first and reading later would make both wait forever.
    let writing = thread::spawn(move || stdin.write_all(input.as_bytes()));
    let answer = take_answer(running);
    // When git stops early, its own answer says why.
    let _ = writing.join();
    answer
}

fn git(folder: &Path, arguments: &[&str]) -> Command {
    let mut git = Command::new("git");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut git, CREATE_NO_WINDOW);
    // Without this, even `git status` can lock the worktree and break an agent's commit.
    git.arg("--no-optional-locks")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git
}

fn take_answer(mut running: Child) -> Result<Vec<u8>, GitError> {
    let answer = read_aside(running.stdout.take());
    let reason = read_aside(running.stderr.take());
    let Ok(answer) = answer.recv_timeout(LONGEST_WAIT) else {
        // Such as a folder on a network drive that is gone. It can have stopped by itself just now.
        let _ = running.kill();
        return Err(GitError::NoAnswer(LONGEST_WAIT.as_secs()));
    };
    let status = running.wait().map_err(GitError::NotStarted)?;
    if !status.success() {
        let reason = reason.recv_timeout(LONGEST_WAIT).unwrap_or_default();
        let reason = String::from_utf8_lossy(&reason).trim().to_owned();
        return Err(GitError::Failed(reason));
    }

    Ok(answer)
}

/// Git writes to two pipes, and waits when one of them is full.
fn read_aside(pipe: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
    let mut pipe = pipe.expect("the output is piped");
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut text = Vec::new();
        // What was read before it failed still counts, and git's own status says the rest.
        let _ = pipe.read_to_end(&mut text);
        // Nobody listens any more after the longest wait.
        let _ = sender.send(text);
    });
    receiver
}
