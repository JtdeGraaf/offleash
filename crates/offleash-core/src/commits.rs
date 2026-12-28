//! The commits of a branch, in the words of who made them.

use std::path::Path;

use crate::git::{GitError, read_git_with_names};
use crate::version::Version;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CommitTitles {
    /// In the order they were made.
    pub latest: Vec<String>,
    /// How many came before those.
    pub earlier: usize,
}

/// Without merges, which only bring in work of others.
pub fn read_commit_titles(
    root: &Path,
    version: &Version,
    base: &str,
    most: usize,
) -> Result<CommitTitles, GitError> {
    let Some(start) = version.find_start(root, base)? else {
        return Ok(CommitTitles::default());
    };
    let range = format!("{start}..{}", version.tip());
    let titles = read_git_with_names(
        root,
        &[
            "log",
            "--reverse",
            "--no-merges",
            "--no-show-signature",
            "--format=%s",
            &range,
        ],
    )?;
    let mut titles: Vec<String> = titles.lines().map(str::to_owned).collect();
    let earlier = titles.len().saturating_sub(most);
    Ok(CommitTitles {
        latest: titles.split_off(earlier),
        earlier,
    })
}
