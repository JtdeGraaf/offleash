use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime};

use thiserror::Error;

use crate::program::{ProgramError, hidden_command, take_answer, take_answer_within};

/// Every command of git that Offleash uses by itself. None of them can change a repository, and that is a promise to the
/// user.
const READING: [&str; 17] = [
    "blame",
    "cat-file",
    "config --get-regexp",
    "diff",
    "for-each-ref",
    // Only counts what an id would be. Nothing is written without `-w`.
    "hash-object -t",
    "log",
    "ls-files",
    "ls-tree",
    "merge-base",
    "reflog show",
    "rev-list",
    "rev-parse",
    "show",
    "show-ref",
    "status",
    "worktree list",
];

/// What it does after the user clicked on a pull request, only for `pull_requests/setting_up.rs`. None of them changes a
/// branch, or a worktree with a branch.
const SETTING_UP: [&str; 4] = [
    "fetch --no-tags --no-prune",
    "worktree add --detach --no-checkout",
    "checkout --quiet --detach --no-overwrite-ignore",
    "update-ref",
];
/// Getting a large repository up to date takes a while on a slow connection.
const LONGEST_SETTING_UP: Duration = Duration::from_secs(10 * 60);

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

/// The moment git gives in seconds. The writer of a commit can fill in any date, also one no calendar has.
pub(crate) fn read_time(seconds: &str) -> Option<SystemTime> {
    let seconds: i64 = seconds.parse().ok()?;
    let away = Duration::from_secs(seconds.unsigned_abs());
    let time = if seconds < 0 {
        SystemTime::UNIX_EPOCH.checked_sub(away)
    } else {
        SystemTime::UNIX_EPOCH.checked_add(away)
    };
    Some(time.unwrap_or(SystemTime::UNIX_EPOCH))
}

/// Runs a git command that prints names or titles as they were written. A commit, and on Linux a file name, can be in an
/// old encoding. Such a file can't be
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

/// Runs a git command that gets the code of a pull request.
pub(crate) fn set_up_with_git(folder: &Path, arguments: &[&str]) -> Result<(), GitError> {
    debug_assert!(
        starts_with_one_of(&SETTING_UP, arguments),
        "git {arguments:?} is not in SETTING_UP"
    );
    let running = hidden_git(folder)
        // Scripts of the repository would run otherwise, and the pull request can bring its own along.
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "submodule.recurse=false"])
        // The pull request can say from which server large files come, and nobody said yes to that.
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .args(arguments)
        .stdin(Stdio::null())
        .spawn()
        .map_err(GitError::NotStarted)?;
    match take_answer_within(running, LONGEST_SETTING_UP) {
        Ok(_) => Ok(()),
        Err(ProgramError::Failed(reason)) => Err(GitError::Failed(without_warnings(&reason))),
        Err(error) => Err(error.into()),
    }
}

/// Git warns about how the hooks are turned off, and the user can't do anything with that.
fn without_warnings(reason: &str) -> String {
    let lines = reason.lines().filter(|line| !line.starts_with("warning: "));
    let lines: Vec<&str> = lines.collect();
    if lines.is_empty() {
        reason.to_owned()
    } else {
        lines.join("\n")
    }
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

/// `symbolic-ref` also changes a branch when it gets a second name.
fn only_reads(arguments: &[&str]) -> bool {
    let mut words = arguments;
    while let ["-c", _, rest @ ..] = words {
        words = rest;
    }
    if let ["symbolic-ref", "--quiet", _] | ["symbolic-ref", "--quiet", "--short", _] = words {
        return true;
    }
    starts_with_one_of(&READING, words)
}

fn starts_with_one_of(known: &[&str], words: &[&str]) -> bool {
    let command = words.join(" ");
    let mut known = known.iter();
    known.any(|start| format!("{command} ").starts_with(&format!("{start} ")))
}

fn git(folder: &Path, arguments: &[&str]) -> Command {
    // The tests run every command, so a new one that writes never gets into a release.
    debug_assert!(only_reads(arguments), "git {arguments:?} is not in READING");
    let mut git = hidden_git(folder);
    git.args(arguments);
    git
}

fn hidden_git(folder: &Path) -> Command {
    let mut git = hidden_command("git");
    // Without the first two, even `git status` or `git diff` can lock the worktree and break an agent's commit.
    git.arg("--no-optional-locks")
        .args(["-c", "diff.autoRefreshIndex=false"])
        // The settings of a repository can name a program here, or leave one running.
        .args(["-c", "core.fsmonitor=false"])
        // Reading can download in a repository without all its history. Nobody is there to type a password.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .arg("-C")
        .arg(folder)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_told_without_warnings_when_there_is_more() {
        let reason = "warning: old style\nfatal: no such ref";
        assert_eq!(without_warnings(reason), "fatal: no such ref");
        assert_eq!(without_warnings("warning: only"), "warning: only");
    }

    #[test]
    fn commands_that_write_are_refused() {
        assert!(only_reads(&["-c", "core.quotePath=false", "diff", "--"]));
        assert!(only_reads(&["symbolic-ref", "--quiet", "HEAD"]));
        for writing in [
            &["commit", "--all"][..],
            &["worktree", "add", "folder"],
            &["symbolic-ref", "HEAD", "refs/heads/main"],
            &["hash-object", "-w", "file"],
            &["-c", "a=b", "switch", "main"],
            &["fetch", "--no-tags", "--no-prune", "origin"],
            &["reset", "--keep", "HEAD"],
        ] {
            assert!(!only_reads(writing), "{writing:?}");
        }
    }
}
