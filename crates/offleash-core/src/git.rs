use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum GitError {
    #[error("git could not be started: {0}")]
    NotStarted(#[source] io::Error),
    #[error("git failed: {0}")]
    Failed(String),
    #[error("git returned text that is not UTF-8")]
    NotUtf8,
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

/// Everything in the worktree that changed since it left `base`, committed or not, as a git patch.
/// Files that were never added to git are not in it.
pub fn read_changes(folder: &Path, base: &str) -> Result<String, GitError> {
    let patch = run_git(
        folder,
        &[
            "diff",
            // The user's own git settings must not change how the patch is written.
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--merge-base",
            "--end-of-options",
            base,
            "--",
        ],
    )?;
    // One file in an old encoding should not hide all other changes.
    Ok(String::from_utf8_lossy(&patch).into_owned())
}

fn run_git(folder: &Path, arguments: &[&str]) -> Result<Vec<u8>, GitError> {
    let output = Command::new("git")
        // Without this, even `git status` can lock the worktree and break an agent's commit.
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .output()
        .map_err(GitError::NotStarted)?;

    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(GitError::Failed(reason));
    }

    Ok(output.stdout)
}
