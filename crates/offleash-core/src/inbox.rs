use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rayon::prelude::*;
use thiserror::Error;

use crate::git::{GitError, find_worktree_root, read_git, read_git_names, read_time};
use crate::settings::{Settings, SettingsError, SettingsFile};
use crate::stacks::Stacks;

const SECONDS_PER_DAY: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// The name of the repository's folder.
    pub repository: String,
    /// Null when a commit is checked out instead of a branch.
    pub branch: Option<String>,
    pub ticket: Option<Ticket>,
    /// What its changes are compared with: the branch it is stacked on, or else the main branch.
    pub base: String,
    /// The last commit or edit. Null when git could not read the worktree.
    pub last_change: Option<SystemTime>,
    /// The title of its last commit. Null when a commit is checked out, or there is none yet.
    pub last_commit: Option<String>,
    /// What git says about each file that is not committed: two letters, a space and the path.
    pub uncommitted: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ticket {
    /// A key such as `HUUS-142`, which can have work in several repositories.
    Key(String),
    /// An issue number, which only means something within its repository.
    Issue { repository: String, number: String },
}

/// Worktrees that belong together: one ticket, or one worktree without a ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub ticket: Option<Ticket>,
    pub worktrees: Vec<Worktree>,
}

impl Worktree {
    /// One that can't be read counts as active, so it isn't hidden without anyone noticing.
    pub fn is_active(&self, now: SystemTime, active_days: u64) -> bool {
        let longest = Duration::from_secs(active_days * SECONDS_PER_DAY);
        self.last_change
            .and_then(|last_change| now.duration_since(last_change).ok())
            .is_none_or(|age| age <= longest)
    }
}

impl Entry {
    /// Whether its work is in more than one repository, so it says more together.
    pub fn has_more_repositories(&self) -> bool {
        let first = self.worktrees.first().map(|one| &one.repository);
        self.worktrees
            .iter()
            .any(|one| Some(&one.repository) != first)
    }
}

/// What to call several worktrees together: the ticket of the first one that has it, or else a branch.
pub fn title_together(worktrees: &[Worktree]) -> String {
    let tickets = worktrees.iter().filter_map(|one| one.ticket.as_ref());
    let ticket = tickets.map(Ticket::text).next();
    let branches = worktrees.iter().filter_map(|one| one.branch.clone());
    let repositories = worktrees.iter().map(|one| one.repository.clone());
    let mut titles = ticket.into_iter().chain(branches).chain(repositories);
    titles.next().unwrap_or_default()
}

impl Ticket {
    pub fn text(&self) -> String {
        match self {
            Self::Key(key) => key.clone(),
            Self::Issue { number, .. } => format!("#{number}"),
        }
    }
}

/// Every worktree of a repository that still exists, wherever it is on disk.
pub fn read_worktrees(repository: &Path, settings: &Settings) -> Result<Vec<Worktree>, GitError> {
    read_details(repository, list_worktrees(repository)?, settings)
}

/// A worktree as git lists it.
struct ListedWorktree {
    path: PathBuf,
    /// The name of the repository's folder.
    repository: String,
    branch: Option<String>,
    /// Zeros when there is none yet.
    commit: String,
}

fn list_worktrees(repository: &Path) -> Result<Vec<ListedWorktree>, GitError> {
    let list = ["worktree", "list", "--porcelain", "-z"];
    let listing = match read_git(repository, &list) {
        // Before git 2.36 there was no `-z`, such as in Ubuntu 22.04.
        Err(GitError::Failed(_)) => read_git(repository, &list[..3])?.replace('\n', "\0"),
        listing => listing?,
    };
    Ok(read_listing(&listing))
}

/// Every line ends with a zero, and an empty one comes after each worktree.
fn read_listing(listing: &str) -> Vec<ListedWorktree> {
    let name = value_of(listing, "worktree ")
        .and_then(|path| Path::new(path).file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let worktrees = listing.split("\0\0").filter_map(|block| {
        let path = PathBuf::from(value_of(block, "worktree ")?);
        // The folder of a bare repository has none.
        let commit = value_of(block, "HEAD ")?.to_owned();
        path.is_dir().then(|| ListedWorktree {
            path,
            repository: name.clone(),
            branch: value_of(block, "branch refs/heads/").map(str::to_owned),
            commit,
        })
    });
    worktrees.collect()
}

fn read_details(
    repository: &Path,
    listed: Vec<ListedWorktree>,
    settings: &Settings,
) -> Result<Vec<Worktree>, GitError> {
    let not_on_a_branch: Vec<&str> = listed
        .iter()
        .filter(|worktree| worktree.branch.is_none())
        .map(|worktree| worktree.commit.as_str())
        .collect();
    let stacks = Stacks::read(repository, &not_on_a_branch, settings)?;
    let worktrees = listed.into_par_iter().map(|worktree| {
        let ListedWorktree {
            path,
            repository,
            branch,
            commit,
        } = worktree;
        let branch = branch.or_else(|| read_branch(&path));
        let name = branch.as_deref();
        let committed_at = match name {
            Some(name) => stacks.changed_at(name),
            None => read_commit_time(&path),
        };
        let uncommitted = read_uncommitted(&path);
        let last_edit = uncommitted
            .as_ref()
            .map(|files| find_last_edit(&path, files));
        Worktree {
            ticket: name.and_then(|name| find_ticket(name, &repository, settings)),
            // In a new repository there is nothing of both.
            last_change: last_edit
                .ok()
                .map(|edit| edit.max(committed_at).unwrap_or(SystemTime::UNIX_EPOCH)),
            uncommitted: uncommitted.unwrap_or_default(),
            last_commit: name.and_then(|name| stacks.last_commit_of(name)),
            base: stacks.find_base(&path, &commit, name),
            repository,
            branch,
            path,
        }
    });
    Ok(worktrees.collect())
}

/// The worktree that `folder` is in, also when its repository is not in the inbox.
pub fn find_worktree(folder: &Path, settings: &Settings) -> Result<Worktree, GitError> {
    let root = find_worktree_root(folder)?;
    let found = find_listed(&root, settings, |worktree| {
        is_same_folder(&worktree.path, &root)
    })?;
    found.ok_or(GitError::NotAWorktree(root))
}

/// The worktree of the same repository that has this branch.
pub(crate) fn find_checked_out(
    folder: &Path,
    branch: &str,
    settings: &Settings,
) -> Result<Option<Worktree>, GitError> {
    find_listed(folder, settings, |worktree| {
        worktree.branch.as_deref() == Some(branch)
    })
}

/// The folder with the repository itself, and not one of the worktrees that were added to it.
pub(crate) fn find_main_folder(folder: &Path) -> Result<PathBuf, GitError> {
    // Git lists the main one first.
    let main = list_worktrees(folder)?.into_iter().next();
    let main = main.ok_or_else(|| GitError::NotAWorktree(folder.to_owned()))?;
    Ok(main.path)
}

/// Only reads the details of the one it finds. There can be a hundred others.
fn find_listed(
    folder: &Path,
    settings: &Settings,
    is_wanted: impl Fn(&ListedWorktree) -> bool,
) -> Result<Option<Worktree>, GitError> {
    let mut listed = list_worktrees(folder)?;
    listed.retain(is_wanted);
    listed.truncate(1);
    if listed.is_empty() {
        return Ok(None);
    }
    Ok(read_details(folder, listed, settings)?.pop())
}

/// The branch a worktree is on. Null when a commit is checked out.
pub fn read_branch(worktree: &Path) -> Option<String> {
    if let Ok(branch) = read_git(worktree, &["symbolic-ref", "--quiet", "HEAD"]) {
        let branch = branch.trim_end();
        return branch.strip_prefix("refs/heads/").map(str::to_owned);
    }
    // During a rebase git leaves the branch for a moment, and comes back to it.
    ["rebase-merge/head-name", "rebase-apply/head-name"]
        .into_iter()
        .find_map(|file| {
            let path = read_git(worktree, &["rev-parse", "--git-path", file]).ok()?;
            let branch = fs::read_to_string(worktree.join(path.trim_end())).ok()?;
            branch
                .trim_end()
                .strip_prefix("refs/heads/")
                .map(str::to_owned)
        })
}

fn is_same_folder(one: &Path, other: &Path) -> bool {
    match (fs::canonicalize(one), fs::canonicalize(other)) {
        (Ok(one), Ok(other)) => one == other,
        _ => false,
    }
}

/// The worktrees of all repositories in the inbox, and what went wrong per repository.
pub fn read_all_worktrees(settings: &Settings) -> (Vec<Worktree>, Vec<(PathBuf, GitError)>) {
    let mut worktrees = Vec::new();
    let mut problems = Vec::new();
    for repository in &settings.repositories {
        match read_worktrees(repository, settings) {
            Ok(found) => worktrees.extend(found),
            Err(error) => problems.push((repository.clone(), error)),
        }
    }
    (without_doubles(worktrees), problems)
}

#[derive(Debug, Error)]
pub enum InboxError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

/// Adds the repository that `folder` is in, unless one of its worktrees is in the inbox already.
pub fn add_to_inbox(folder: &Path, settings: &SettingsFile) -> Result<(), InboxError> {
    let folders = list_worktrees(folder)?.into_iter();
    let folders: Vec<PathBuf> = folders.map(|worktree| worktree.path).collect();
    let same = |folder: &PathBuf| fs::canonicalize(folder).ok();
    let known: HashSet<PathBuf> = folders.iter().filter_map(same).collect();
    let mut added = settings.read()?.repositories.into_iter();
    let is_added = added.any(|added| same(&added).is_some_and(|added| known.contains(&added)));
    // Git lists the main one first.
    if let Some(main) = folders.first().filter(|_| !is_added) {
        settings.add_repository(main)?;
    }
    Ok(())
}

/// Two added folders can be worktrees of the same repository.
pub fn without_doubles(mut worktrees: Vec<Worktree>) -> Vec<Worktree> {
    let mut known = HashSet::new();
    worktrees.retain(|worktree| known.insert(worktree.path.clone()));
    worktrees
}

/// Puts work on the same ticket together, with the latest work on top.
pub fn group_by_ticket(mut worktrees: Vec<Worktree>) -> Vec<Entry> {
    worktrees.sort_by_key(|worktree| Reverse(worktree.last_change));
    let mut entries: Vec<Entry> = Vec::new();
    for worktree in worktrees {
        let same_ticket = entries
            .iter_mut()
            .find(|entry| entry.ticket.is_some() && entry.ticket == worktree.ticket);
        match same_ticket {
            Some(entry) => entry.worktrees.push(worktree),
            None => entries.push(Entry {
                ticket: worktree.ticket.clone(),
                worktrees: vec![worktree],
            }),
        }
    }
    entries
}

fn value_of<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    block.split('\0').find_map(|line| line.strip_prefix(name))
}

fn find_ticket(branch: &str, repository: &str, settings: &Settings) -> Option<Ticket> {
    if let Some(key) = settings.ticket_pattern.find(branch) {
        return Some(Ticket::Key(key.as_str().to_owned()));
    }
    let number = settings.issue_pattern.captures(branch)?.get(1)?;
    Some(Ticket::Issue {
        repository: repository.to_owned(),
        number: number.as_str().to_owned(),
    })
}

fn read_commit_time(worktree: &Path) -> Option<SystemTime> {
    let seconds = read_git(
        worktree,
        &["log", "-1", "--no-show-signature", "--format=%ct"],
    )
    .ok()?;
    read_time(seconds.trim_end())
}

fn read_uncommitted(worktree: &Path) -> Result<Vec<String>, GitError> {
    read_git_names(
        worktree,
        &[
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            // Otherwise a new folder is one line, and an edit in it changes nothing about the folder itself.
            "--untracked-files=all",
        ],
    )
}

impl Worktree {
    /// How many files git could not merge by itself.
    pub fn conflicts(&self) -> usize {
        let files = self.uncommitted.iter();
        // As `git status` calls them.
        let files = files.filter_map(|line| line.get(..2));
        let conflicts = ["DD", "AU", "UD", "UA", "DU", "AA", "UU"];
        files.filter(|status| conflicts.contains(status)).count()
    }
}

/// Null when every file is committed.
fn find_last_edit(worktree: &Path, uncommitted: &[String]) -> Option<SystemTime> {
    uncommitted
        .iter()
        .filter_map(|line| line.get(3..))
        .filter_map(|path| fs::metadata(worktree.join(path)).ok()?.modified().ok())
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Before git 2.36 the list could not have zeros.
    #[test]
    fn the_list_of_an_older_git_is_read_too() {
        let folder = tempfile::TempDir::new().unwrap();
        let path = folder.path().display();
        let lines = format!(
            "worktree {path}\nHEAD 12ab\nbranch refs/heads/main\n\nworktree {path}\nHEAD 34cd\ndetached\n\n"
        );

        let listed = read_listing(&lines.replace('\n', "\0"));

        let found: Vec<(Option<&str>, &str)> = listed
            .iter()
            .map(|worktree| (worktree.branch.as_deref(), worktree.commit.as_str()))
            .collect();
        assert_eq!(found, [(Some("main"), "12ab"), (None, "34cd")]);
        assert!(listed.iter().all(|worktree| worktree.path == folder.path()));
    }
}
