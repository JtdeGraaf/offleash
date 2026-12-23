//! The branches of a repository, and which ones are stacked on each other.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::git::{GitError, find_commit, read_git};
use crate::inbox::{Worktree, find_checked_out, find_main_branch, find_worktree};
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

struct Branch {
    name: String,
    /// The name without the server, when it is a branch on a server.
    name_on_server: Option<String>,
    commit: String,
    changed_at: SystemTime,
}

/// All branches, and the commits in them that are not in the main branch yet.
pub(crate) struct Stacks {
    main: String,
    /// The last changed first.
    branches: Vec<Branch>,
    commits: HashMap<String, UnmergedCommit>,
}

struct UnmergedCommit {
    /// Every commit comes before its parents.
    position: usize,
    /// The first one is what it was written on, the others were merged into it.
    parents: Vec<String>,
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

impl Stacks {
    /// `tips` are commits to know about that may not be in a branch.
    pub(crate) fn read(root: &Path, tips: &[&str], settings: &Settings) -> Result<Self, GitError> {
        let main = find_main_branch(root, &settings.base_branches);
        let branches = list_branches(root)?;
        // Without a main branch, or without any commit yet, nothing is stacked.
        let main_commit = find_commit(root, &main).ok().filter(|_| main != "HEAD");
        let commits = match main_commit {
            Some(main_commit) => read_unmerged(root, tips, &main_commit)?,
            None => HashMap::new(),
        };
        Ok(Self {
            main,
            branches,
            commits,
        })
    }

    /// The branch that `tip` is stacked on, or else the main branch.
    pub(crate) fn find_base(&self, root: &Path, tip: &str, own: Option<&str>) -> String {
        let below = self.find_below(root, tip, own);
        below
            .into_iter()
            .next()
            .unwrap_or_else(|| self.main.clone())
    }

    /// When the last commit of a branch was made.
    pub(crate) fn changed_at(&self, name: &str) -> Option<SystemTime> {
        let mut branches = self.branches.iter();
        Some(branches.find(|branch| branch.name == name)?.changed_at)
    }

    /// Branches this one is built on, the closest first.
    fn find_below(&self, root: &Path, tip: &str, own: Option<&str>) -> Vec<String> {
        let inside = self.commits_in(tip);
        let written_here: HashSet<&str> = self.written_on(tip).collect();
        let is_below = |branch: &&Branch| {
            if own.is_some_and(|own| self.is_same_branch(branch, own)) {
                return false;
            }
            if branch.commit == tip {
                return inside.contains(tip) && self.is_started_on(root, tip, own, branch);
            }
            // A branch that was only merged into this one is not what it was built on.
            inside.contains(branch.commit.as_str())
                && self
                    .written_on(&branch.commit)
                    .any(|commit| written_here.contains(commit))
        };
        let mut below: Vec<&Branch> = self.branches.iter().filter(is_below).collect();
        below.sort_by_key(|branch| self.commits[&branch.commit].position);
        below
            .into_iter()
            .map(|branch| branch.name.clone())
            .collect()
    }

    /// Branches with all work of this one and more. Everything would be, for one without work of its own.
    fn find_above(&self, tip: &str) -> Vec<String> {
        if !self.commits.contains_key(tip) {
            return Vec::new();
        }
        let mut above: Vec<(usize, &str)> = self
            .branches
            .iter()
            .filter(|branch| branch.commit != tip)
            .filter_map(|branch| {
                let inside = self.commits_in(&branch.commit);
                let is_above = inside.contains(tip);
                is_above.then_some((inside.len(), branch.name.as_str()))
            })
            .collect();
        above.sort_by_key(|&(commits, name)| (Reverse(commits), name));
        above.into_iter().map(|(_, name)| name.to_owned()).collect()
    }

    /// Every commit in `tip` that is not in the main branch.
    fn commits_in<'a>(&'a self, tip: &'a str) -> HashSet<&'a str> {
        let mut found = HashSet::new();
        let mut next = vec![tip];
        while let Some(id) = next.pop() {
            if let Some(commit) = self.commits.get(id)
                && found.insert(id)
            {
                next.extend(commit.parents.iter().map(String::as_str));
            }
        }
        found
    }

    /// The commit and what it was written on, back to the main branch. Without what was merged into it.
    fn written_on<'a>(&'a self, tip: &'a str) -> impl Iterator<Item = &'a str> {
        let mut next = Some(tip);
        std::iter::from_fn(move || {
            let id = next?;
            let commit = self.commits.get(id)?;
            next = commit.parents.first().map(String::as_str);
            Some(id)
        })
    }

    /// A branch and its copy on a server are the same work.
    fn is_same_branch(&self, branch: &Branch, name: &str) -> bool {
        let own = self.branches.iter().find(|branch| branch.name == name);
        let name = own
            .and_then(|own| own.name_on_server.as_deref())
            .unwrap_or(name);
        branch.name_on_server.as_deref().unwrap_or(&branch.name) == name
    }

    /// Whether `own` was made on `other`, when both have the same commits.
    fn is_started_on(&self, root: &Path, tip: &str, own: Option<&str>, other: &Branch) -> bool {
        own.is_some_and(|own| is_new_at(root, own, tip))
            && (other.name_on_server.is_some() || !is_new_at(root, &other.name, tip))
    }
}

/// Whether a branch was made on this commit, and has none of its own yet.
fn is_new_at(root: &Path, name: &str, commit: &str) -> bool {
    let branch = format!("refs/heads/{name}");
    let history = read_git(
        root,
        &["log", "--walk-reflogs", "--format=%H", &branch, "--"],
    );
    // Without a history there is nothing that says so.
    history.is_ok_and(|history| history.lines().last() == Some(commit))
}

fn read_unmerged(
    root: &Path,
    tips: &[&str],
    main_commit: &str,
) -> Result<HashMap<String, UnmergedCommit>, GitError> {
    let mut arguments = vec![
        "rev-list",
        "--topo-order",
        "--parents",
        "--branches",
        "--remotes",
    ];
    arguments.extend(tips);
    arguments.extend(["--not", main_commit, "--"]);
    let listing = read_git(root, &arguments)?;
    let commits = listing.lines().enumerate().filter_map(|(position, line)| {
        let mut ids = line.split(' ').map(str::to_owned);
        let id = ids.next()?;
        let parents = ids.collect();
        Some((id, UnmergedCommit { position, parents }))
    });
    Ok(commits.collect())
}

/// The last changed branch first.
fn list_branches(root: &Path) -> Result<Vec<Branch>, GitError> {
    let listing = read_git(
        root,
        &[
            "for-each-ref",
            "--sort=refname",
            "--sort=-committerdate",
            "--format=%(refname)%09%(objectname)%09%(committerdate:unix)%09%(symref)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let refs: Vec<(&str, &str, SystemTime)> = listing
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let (name, commit) = (parts.next()?, parts.next()?);
            let seconds = parts.next()?.parse().ok()?;
            let is_other_name = !parts.next()?.is_empty();
            let changed_at = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
            (!is_other_name).then_some((name, commit, changed_at))
        })
        .collect();
    let local: HashSet<(&str, &str)> = refs
        .iter()
        .filter_map(|&(name, commit, _)| Some((name.strip_prefix("refs/heads/")?, commit)))
        .collect();
    let branches = refs.iter().filter_map(|&(name, commit, changed_at)| {
        let (name, name_on_server) = match name.strip_prefix("refs/remotes/") {
            None => (name.strip_prefix("refs/heads/")?, None),
            Some(name) => (name, Some(name.split_once('/')?.1)),
        };
        // Pushed and nothing new since: one of the two is enough.
        if name_on_server.is_some_and(|name| local.contains(&(name, commit))) {
            return None;
        }
        Some(Branch {
            name: name.to_owned(),
            name_on_server: name_on_server.map(str::to_owned),
            commit: commit.to_owned(),
            changed_at,
        })
    });
    Ok(branches.collect())
}
