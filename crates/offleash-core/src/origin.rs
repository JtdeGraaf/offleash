//! Finds the commit a line comes from.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::changes::FileChange;
use crate::comments::Side;
use crate::git::{GitError, read_git};

/// What git calls code that is not committed yet.
const NO_COMMIT: char = '0';

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineOrigin {
    NotCommitted,
    Commit(Commit),
}

/// The commit that wrote a line, or last changed more of it than its layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// Short, as people write it.
    pub id: String,
    pub author: String,
    pub written_at: SystemTime,
    pub title: String,
    /// The rest of the message. Empty when there is none.
    pub explanation: String,
    /// Where the line was in that commit. Null when it was in the same file.
    pub other_path: Option<String>,
}

/// Old lines are looked up as they were when the worktree left `base`, new ones as they are on disk now.
pub fn find_line_origin(
    root: &Path,
    base: &str,
    change: &FileChange,
    side: Side,
    line: usize,
) -> Result<LineOrigin, GitError> {
    let range = format!("{line},{line}");
    let mut arguments = vec![
        "-c",
        "core.quotePath=false",
        "blame",
        "--porcelain",
        // Not the commit that only moved or indented the line.
        "-w",
        "-C",
        "-L",
        &range,
    ];
    let start;
    let path = match side {
        Side::Old => {
            start = read_git(root, &["merge-base", "--end-of-options", base, "HEAD"])?;
            arguments.push(start.trim_end());
            change.old_path()
        }
        Side::New if !is_tracked(root, &change.path)? => return Ok(LineOrigin::NotCommitted),
        Side::New => &change.path,
    };
    arguments.extend(["--", path]);
    let found = read_git(root, &arguments)?;
    read_origin(root, &found, path)
}

fn is_tracked(root: &Path, path: &str) -> Result<bool, GitError> {
    let pattern = format!(":(literal){path}");
    Ok(!read_git(root, &["ls-files", "--", &pattern])?.is_empty())
}

fn read_origin(root: &Path, found: &str, path: &str) -> Result<LineOrigin, GitError> {
    let id = found.split(' ').next().unwrap_or_default();
    if id.trim_start_matches(NO_COMMIT).is_empty() {
        return Ok(LineOrigin::NotCommitted);
    }
    let path_then = found
        .lines()
        .find_map(|line| line.strip_prefix("filename "))
        .filter(|path_then| *path_then != path);
    let commit = read_git(
        root,
        &[
            "show",
            "--no-patch",
            "--no-show-signature",
            "--format=%h%x00%an%x00%at%x00%s%x00%b",
            id,
        ],
    )?;
    let parts: Vec<&str> = commit.splitn(5, '\0').collect();
    let &[id, author, seconds, title, explanation] = parts.as_slice() else {
        return Err(GitError::Failed(commit));
    };
    let seconds = seconds
        .parse()
        .map_err(|_| GitError::Failed(commit.clone()))?;
    Ok(LineOrigin::Commit(Commit {
        id: id.to_owned(),
        author: author.to_owned(),
        written_at: SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
        title: title.to_owned(),
        explanation: explanation.trim().to_owned(),
        other_path: path_then.map(str::to_owned),
    }))
}
