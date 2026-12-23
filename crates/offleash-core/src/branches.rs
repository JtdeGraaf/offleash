//! The branches of a repository, and which ones are stacked on each other.

use std::path::Path;

use rayon::prelude::*;

use crate::git::{GitError, read_git};
use crate::inbox::{Worktree, find_main_branch, find_worktree, read_worktrees};
use crate::settings::Settings;
use crate::version::Version;

/// The other branches, seen from one of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Branches {
    /// Built on top of this one, the highest first.
    pub above: Vec<String>,
    /// What this one is built on, the closest first. Ends with the main branch.
    pub below: Vec<String>,
    /// The last changed first.
    pub others: Vec<String>,
}

/// Where the code of a branch is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchPlace {
    /// Checked out, so edits show up right away.
    Worktree(Worktree),
    /// Only in git.
    Git { version: Version, base: String },
}

pub(crate) struct Branch {
    name: String,
    commit: String,
}

impl Branches {
    /// `own` is the name of the branch itself. Null when a commit is checked out.
    pub fn read(
        root: &Path,
        version: &Version,
        own: Option<&str>,
        settings: &Settings,
    ) -> Result<Self, GitError> {
        let all = list_branches(root, &[])?;
        let main = find_main_branch(root, &settings.base_branches);
        let mut below = find_below(root, version.tip(), &main, &all)?;
        below.retain(|name| *name != main);
        let mut above = find_above(root, version.tip(), &main)?;
        above.retain(|name| *name != main && Some(name.as_str()) != own);
        let others = all
            .into_iter()
            .map(|branch| branch.name)
            .filter(|name| {
                Some(name.as_str()) != own
                    && *name != main
                    && !below.contains(name)
                    && !above.contains(name)
            })
            .collect();
        below.push(main);
        Ok(Self {
            above,
            below,
            others,
        })
    }
}

/// Finds a branch, seen from the worktree that `folder` is in. Without a name it is that worktree.
pub fn find_branch(
    folder: &Path,
    name: Option<&str>,
    settings: &Settings,
) -> Result<BranchPlace, GitError> {
    let Some(name) = name else {
        return find_worktree(folder, settings).map(BranchPlace::Worktree);
    };
    let worktrees = read_worktrees(folder, settings)?;
    let checked_out = worktrees
        .into_iter()
        .find(|worktree| worktree.branch.as_deref() == Some(name));
    if let Some(worktree) = checked_out {
        return Ok(BranchPlace::Worktree(worktree));
    }
    let version = Version::of_branch(folder, name)?;
    let main = find_main_branch(folder, &settings.base_branches);
    let base = find_base(folder, version.tip(), &main, &list_branches(folder, &[])?);
    Ok(BranchPlace::Git { version, base })
}

/// The branch that `tip` is stacked on, or else the main branch.
pub(crate) fn find_base(root: &Path, tip: &str, main: &str, all: &[Branch]) -> String {
    // A new repository has no commit yet.
    let below = find_below(root, tip, main, all).unwrap_or_default();
    below.into_iter().next().unwrap_or_else(|| main.to_owned())
}

/// The last changed branch first.
pub(crate) fn list_branches(root: &Path, only: &[&str]) -> Result<Vec<Branch>, GitError> {
    let mut arguments = vec![
        "for-each-ref",
        "--sort=refname",
        "--sort=-committerdate",
        "--format=%(refname)%09%(objectname)%09%(symref)",
    ];
    arguments.extend(only);
    arguments.extend(["refs/heads", "refs/remotes"]);
    let listing = read_git(root, &arguments)?;
    let refs: Vec<(&str, &str)> = listing
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let (name, commit, other_name) = (parts.next()?, parts.next()?, parts.next()?);
            other_name.is_empty().then_some((name, commit))
        })
        .collect();
    let branches = refs.iter().filter_map(|&(name, commit)| {
        let name = match name.strip_prefix("refs/remotes/") {
            None => name.strip_prefix("refs/heads/")?,
            Some(remote_name) => {
                let (_, name) = remote_name.split_once('/')?;
                let local = format!("refs/heads/{name}");
                // Pushed and nothing new since: one of the two is enough.
                if refs.contains(&(local.as_str(), commit)) {
                    return None;
                }
                remote_name
            }
        };
        Some(Branch {
            name: name.to_owned(),
            commit: commit.to_owned(),
        })
    });
    Ok(branches.collect())
}

/// Branches with a part of the work since the main branch, the closest first.
fn find_below(root: &Path, tip: &str, main: &str, all: &[Branch]) -> Result<Vec<String>, GitError> {
    let commits = read_git(
        root,
        &[
            "rev-list",
            "--topo-order",
            "--end-of-options",
            &format!("{main}..{tip}"),
        ],
    )?;
    let below = commits
        .lines()
        // A branch with exactly the same work is not below it.
        .skip(1)
        .flat_map(|commit| all.iter().filter(move |branch| branch.commit == commit))
        .map(|branch| branch.name.clone());
    Ok(below.collect())
}

/// Branches with all work of this one and more. Everything would be, for one without work of its own.
fn find_above(root: &Path, tip: &str, main: &str) -> Result<Vec<String>, GitError> {
    let count = |from: &str, to: &str| -> Result<usize, GitError> {
        let range = format!("{from}..{to}");
        let count = read_git(root, &["rev-list", "--count", "--end-of-options", &range])?;
        count
            .trim_end()
            .parse()
            .map_err(|_| GitError::Failed(count))
    };
    if count(main, tip)? == 0 {
        return Ok(Vec::new());
    }
    let mut above: Vec<(usize, String)> = list_branches(root, &["--contains", tip])?
        .into_par_iter()
        .map(|branch| Ok((count(tip, &branch.commit)?, branch.name)))
        .collect::<Result<_, GitError>>()?;
    above.retain(|(commits, _)| *commits > 0);
    above.sort_by(|(one, one_name), (other, other_name)| {
        other.cmp(one).then_with(|| one_name.cmp(other_name))
    });
    Ok(above.into_iter().map(|(_, name)| name).collect())
}
