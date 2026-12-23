//! The branches of a repository, seen from one of them.

use std::path::Path;

use crate::git::{GitError, find_commit};
use crate::inbox::{Worktree, find_checked_out, find_worktree};
use crate::settings::Settings;
use crate::stacks::Stacks;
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

impl Branches {
    /// `own` is the name of the branch itself. Null when a commit is checked out.
    pub fn read(
        root: &Path,
        version: &Version,
        own: Option<&str>,
        settings: &Settings,
    ) -> Result<Self, GitError> {
        let tip = find_commit(root, version.tip())?;
        let stacks = Stacks::read(root, &[&tip], settings)?;
        let main = &stacks.main;
        let mut below = stacks.find_below(root, &tip, own);
        below.retain(|name| name != main);
        let mut above = stacks.find_above(&tip);
        above.retain(|name| name != main && Some(name.as_str()) != own);
        let others = stacks
            .branches
            .iter()
            .map(|branch| &branch.name)
            .filter(|name| {
                Some(name.as_str()) != own
                    && *name != main
                    && !below.contains(name)
                    && !above.contains(name)
            })
            .cloned()
            .collect();
        below.push(main.clone());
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
    if let Some(worktree) = find_checked_out(folder, name, settings)? {
        return Ok(BranchPlace::Worktree(worktree));
    }
    let version = Version::of_branch(folder, name)?;
    let base = Stacks::read(folder, &[], settings)?.find_base(folder, version.tip(), Some(name));
    Ok(BranchPlace::Git { version, base })
}
