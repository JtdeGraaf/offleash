use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use thiserror::Error;

use crate::program::{ProgramError, hidden_command, take_answer};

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
    #[error("git gave an answer that Offleash can't read: {0}")]
    NotUnderstood(String),
    #[error("there is no branch or commit {0}")]
    NotFound(String),
    #[error("{} is not a git worktree", .0.display())]
    NotAWorktree(PathBuf),
}

impl From<ProgramError> for GitError {
    fn from(error: ProgramError) -> Self {
        match error {
            ProgramError::NotStarted(reason) => Self::NotStarted(reason),
            ProgramError::Failed(reason) => Self::Failed(reason),
            ProgramError::NoAnswer(seconds) => Self::NoAnswer(seconds),
        }
    }
}

/// Runs a git command that only reads `folder` and returns what it prints.
pub fn read_git(folder: &Path, arguments: &[&str]) -> Result<String, GitError> {
    String::from_utf8(run_git(folder, arguments)?).map_err(|_| GitError::NotUtf8)
}

/// Runs a git command that prints file names as they are. On Linux a name can be in an old encoding. Such a file can't be
/// opened with the name given here, but it doesn't hide the others.
pub(crate) fn read_git_with_names(folder: &Path, arguments: &[&str]) -> Result<String, GitError> {
    Ok(String::from_utf8_lossy(&run_git(folder, arguments)?).into_owned())
}

/// The file names from a git command that puts a zero after each one.
pub(crate) fn read_git_names(folder: &Path, arguments: &[&str]) -> Result<Vec<String>, GitError> {
    let listing = read_git_with_names(folder, arguments)?;
    Ok(listing.split_terminator('\0').map(str::to_owned).collect())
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
    Ok(take_answer(running)?)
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
    Ok(answer?)
}

fn git(folder: &Path, arguments: &[&str]) -> Command {
    let mut git = hidden_command("git");
    // Without the first two, even `git status` or `git diff` can lock the worktree and break an agent's commit.
    git.arg("--no-optional-locks")
        .args(["-c", "diff.autoRefreshIndex=false"])
        // The settings of a repository can name a program here, or leave one running.
        .args(["-c", "core.fsmonitor=false"])
        // Reading can download in a repository without all its history. Nobody is there to type a password.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git
}
