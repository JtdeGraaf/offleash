use std::io;
use std::path::Path;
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

    String::from_utf8(output.stdout).map_err(|_| GitError::NotUtf8)
}
