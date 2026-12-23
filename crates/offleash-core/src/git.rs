use std::collections::HashSet;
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

/// Which of these commits are not on this PC.
pub(crate) fn find_missing_commits(
    root: &Path,
    commits: &[&str],
) -> Result<HashSet<String>, GitError> {
    if commits.is_empty() {
        return Ok(HashSet::new());
    }
    // Git reads one for each line.
    let asked: String = commits.iter().map(|commit| format!("{commit}\n")).collect();
    let answer = run_git_with_input(root, &["cat-file", "--batch-check"], asked)?;
    let answer = String::from_utf8(answer).map_err(|_| GitError::NotUtf8)?;
    let missing = answer
        .lines()
        .filter_map(|line| line.strip_suffix(" missing"));
    Ok(missing.map(str::to_owned).collect())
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
    // Without this, even `git status` can lock the worktree and break an agent's commit.
    git.arg("--no-optional-locks")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git
}
