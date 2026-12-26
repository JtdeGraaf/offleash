//! Finds the commits that made a line what it is.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::changes::FileChange;
use crate::comments::Side;
use crate::git::{GitError, read_git, run_git};
use crate::version::Version;

/// What git calls code that is not committed yet.
const NO_COMMIT: char = '0';
const COMMIT_FORMAT: &str = "--format=%x01%h%x00%an%x00%at%x00%s%x00%b";
const COMMIT_START: char = '\u{1}';

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineOrigin {
    NotCommitted,
    Committed(LineHistory),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHistory {
    /// The latest first, and never empty.
    pub commits: Vec<Commit>,
    /// There are older ones that were not read.
    pub has_more: bool,
}

/// A commit that wrote or changed a line.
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

/// The latest commit is the last one that changed more of the line than its layout.
///
/// Old lines are looked up as they were when this version left `base`, new ones as they are in it now.
pub fn find_line_origin(
    root: &Path,
    version: &Version,
    base: &str,
    change: &FileChange,
    side: Side,
    line: usize,
    most_commits: usize,
) -> Result<LineOrigin, GitError> {
    let range = format!("{line},{line}");
    let mut arguments = vec![
        "-c",
        "core.quotePath=false",
        "blame",
        "--porcelain",
        // A converter can start another program, and gives other lines than the file has.
        "--no-textconv",
        // Not the commit that only moved or indented the line.
        "-w",
        "-C",
        "-L",
        &range,
    ];
    let start;
    let path = match side {
        Side::Old => {
            start = version
                .find_start(root, base)?
                .ok_or_else(|| GitError::NotFound(base.to_owned()))?;
            arguments.push(&start);
            change.old_path()
        }
        Side::New if *version == Version::Worktree && !is_tracked(root, &change.path)? => {
            return Ok(LineOrigin::NotCommitted);
        }
        Side::New => {
            if let Version::Branch { commit, .. } = version {
                arguments.push(commit);
            }
            change.path.clone()
        }
    };
    arguments.extend(["--", &path]);
    // The line itself is in the answer, and can be in an old encoding.
    let found = String::from_utf8_lossy(&run_git(root, &arguments)?).into_owned();
    read_origin(root, &found, &path, most_commits)
}

fn is_tracked(root: &Path, path: &str) -> Result<bool, GitError> {
    let pattern = format!(":(literal){path}");
    Ok(!read_git(root, &["ls-files", "--", &pattern])?.is_empty())
}

fn read_origin(
    root: &Path,
    found: &str,
    path: &str,
    most_commits: usize,
) -> Result<LineOrigin, GitError> {
    // `<commit> <line in that commit> <line now> <count>`
    let mut start = found.split_whitespace();
    let (Some(id), Some(line_then)) = (start.next(), start.next()) else {
        return Err(GitError::Failed(found.to_owned()));
    };
    if id.trim_start_matches(NO_COMMIT).is_empty() {
        return Ok(LineOrigin::NotCommitted);
    }
    let path_then = found
        .lines()
        .find_map(|line| line.strip_prefix("filename "))
        .unwrap_or(path);
    let latest = read_git(
        root,
        &[
            "show",
            "--no-patch",
            "--no-show-signature",
            COMMIT_FORMAT,
            id,
        ],
    )?;
    let mut latest = read_commit(latest.trim_start_matches(COMMIT_START))?;
    latest.other_path = (path_then != path).then(|| path_then.to_owned());

    let older = read_git(
        root,
        &[
            "log",
            "--no-patch",
            "--no-show-signature",
            COMMIT_FORMAT,
            // The latest one is in this list too, and one more tells whether there are others.
            &format!("--max-count={}", most_commits + 1),
            &format!("-L{line_then},{line_then}:{path_then}"),
            id,
        ],
    )?;
    let mut commits = vec![latest];
    for commit in older.split(COMMIT_START).skip(1) {
        let commit = read_commit(commit)?;
        if commit.id != commits[0].id {
            commits.push(commit);
        }
    }
    let has_more = commits.len() > most_commits;
    commits.truncate(most_commits);
    Ok(LineOrigin::Committed(LineHistory { commits, has_more }))
}

fn read_commit(commit: &str) -> Result<Commit, GitError> {
    let not_understood = || GitError::Failed(commit.to_owned());
    let parts: Vec<&str> = commit.splitn(5, '\0').collect();
    let &[id, author, seconds, title, explanation] = parts.as_slice() else {
        return Err(not_understood());
    };
    let seconds = seconds.parse().map_err(|_| not_understood())?;
    Ok(Commit {
        id: id.to_owned(),
        author: author.to_owned(),
        written_at: SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
        title: title.to_owned(),
        explanation: explanation.trim().to_owned(),
        other_path: None,
    })
}
