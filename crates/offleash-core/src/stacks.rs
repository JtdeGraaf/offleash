//! Which branches are built on which.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::SystemTime;

use crate::git::{GitError, find_commit, read_git, read_git_with_names, read_time};
use crate::settings::Settings;

pub(crate) struct Branch {
    pub name: String,
    /// The name without the server, when it is a branch on a server.
    name_on_server: Option<String>,
    commit: String,
    changed_at: SystemTime,
    /// The title of its last commit.
    title: String,
}

/// All branches, and the commits in them that are not in the main branch yet.
pub(crate) struct Stacks {
    pub main: String,
    /// The last changed first.
    pub branches: Vec<Branch>,
    commits: HashMap<String, UnmergedCommit>,
}

struct UnmergedCommit {
    /// Every commit comes before its parents.
    position: usize,
    /// The first one is what it was written on, the others were merged into it.
    parents: Vec<String>,
}

impl Stacks {
    /// `tips` are commits to know about that may not be in a branch.
    pub fn read(root: &Path, tips: &[&str], settings: &Settings) -> Result<Self, GitError> {
        let main = find_main_branch(root, &settings.base_branches);
        let branches = list_branches(root)?;
        // Without a main branch nothing is stacked.
        let commits = match find_main_commit(root, settings) {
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
    pub fn find_base(&self, root: &Path, tip: &str, own: Option<&str>) -> String {
        let below = self.find_below(root, tip, own);
        below
            .into_iter()
            .next()
            .unwrap_or_else(|| self.main.clone())
    }

    /// When the last commit of a branch was made.
    pub fn changed_at(&self, name: &str) -> Option<SystemTime> {
        let mut branches = self.branches.iter();
        Some(branches.find(|branch| branch.name == name)?.changed_at)
    }

    pub fn last_commit_of(&self, name: &str) -> Option<String> {
        let mut branches = self.branches.iter();
        let branch = branches.find(|branch| branch.name == name)?;
        Some(branch.title.clone())
    }

    /// Branches this one is built on, the closest first.
    pub fn find_below(&self, root: &Path, tip: &str, own: Option<&str>) -> Vec<String> {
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
        let mut below: Vec<(usize, &Branch)> = self
            .branches
            .iter()
            .filter(is_below)
            .map(|branch| (self.commits[&branch.commit].position, branch))
            .collect();
        below.sort_by_key(|(position, _)| *position);
        let closest = below.first().map(|(position, _)| *position);
        let went_on = self.branches.iter().filter_map(|branch| {
            let is_own = own.is_some_and(|own| self.is_same_branch(branch, own));
            if is_own || inside.contains(branch.commit.as_str()) {
                return None;
            }
            let split = self
                .written_on(&branch.commit)
                .find(|commit| written_here.contains(commit))?;
            let position = self.commits[split].position;
            // Reading what happened to a branch takes a while.
            let is_closer = split != tip && closest.is_none_or(|closest| position < closest);
            (is_closer && had_as_own_work(root, &branch.name, split)).then_some((position, branch))
        });
        let went_on = went_on.min_by_key(|(position, _)| *position);
        let all = went_on.into_iter().chain(below);
        all.map(|(_, branch)| branch.name.clone()).collect()
    }

    /// Branches with all work of this one and more. Everything would be, for one without work of its own.
    pub fn find_above(&self, tip: &str) -> Vec<String> {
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
    read_tips(root, name).last().map(String::as_str) == Some(commit)
}

/// Whether this was once the last commit of a branch, and not what the branch was made on. Another branch that was made on
/// it is built on this one, also when this one has newer commits by now.
fn had_as_own_work(root: &Path, name: &str, commit: &str) -> bool {
    let tips = read_tips(root, name);
    let own = tips.split_last().map_or(&[][..], |(_, own)| own);
    own.iter().any(|tip| tip == commit)
}

/// Every commit a branch was at, the latest first. Empty without a history.
fn read_tips(root: &Path, name: &str) -> Vec<String> {
    let branch = format!("refs/heads/{name}");
    let history = read_git(
        root,
        &[
            "log",
            "--walk-reflogs",
            "--no-show-signature",
            "--format=%H",
            &branch,
            "--",
        ],
    );
    let history = history.unwrap_or_default();
    history.lines().map(str::to_owned).collect()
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
    let listing = read_git_with_names(
        root,
        &[
            "for-each-ref",
            "--sort=refname",
            "--sort=-committerdate",
            "--format=%(refname)%09%(objectname)%09%(committerdate:unix)%09%(symref)%09%(contents:subject)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let refs: Vec<(&str, &str, SystemTime, &str)> = listing
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(5, '\t');
            let (name, commit) = (parts.next()?, parts.next()?);
            let changed_at = read_time(parts.next()?)?;
            let is_other_name = !parts.next()?.is_empty();
            let title = parts.next()?;
            (!is_other_name).then_some((name, commit, changed_at, title))
        })
        .collect();
    let local: HashSet<(&str, &str)> = refs
        .iter()
        .filter_map(|&(name, commit, ..)| Some((name.strip_prefix("refs/heads/")?, commit)))
        .collect();
    let branches = refs
        .iter()
        .filter_map(|&(name, commit, changed_at, title)| {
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
                title: title.to_owned(),
            })
        });
    Ok(branches.collect())
}

/// What work starts from and ends in.
/// Null without a main branch, or without any commit yet.
pub(crate) fn find_main_commit(root: &Path, settings: &Settings) -> Option<String> {
    let main = find_main_branch(root, &settings.base_branches);
    find_commit(root, &main).ok().filter(|_| main != "HEAD")
}

fn find_main_branch(repository: &Path, base_branches: &[String]) -> String {
    let remote_head = [
        "symbolic-ref",
        "--quiet",
        "--short",
        "refs/remotes/origin/HEAD",
    ];
    let exists = |branch: &str| {
        let commit = format!("{branch}^{{commit}}");
        read_git(repository, &["rev-parse", "--verify", "--quiet", &commit]).is_ok()
    };
    if let Ok(name) = read_git(repository, &remote_head) {
        // It can still name a branch that got another name on the server.
        let name = name.trim_end();
        if exists(name) {
            return name.to_owned();
        }
    }
    // The version on the server first: compared with itself, work on the main branch would not show.
    let candidates = base_branches
        .iter()
        .map(|branch| format!("origin/{branch}"))
        .chain(base_branches.iter().cloned());
    candidates
        .into_iter()
        .find(|branch| exists(branch))
        // Without a main branch there is still the work that isn't committed.
        .unwrap_or_else(|| "HEAD".to_owned())
}
