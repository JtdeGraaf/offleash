//! Puts the code of a pull request in a worktree of its own. Besides `updates.rs`, this is the only place where Offleash
//! changes something outside its own data folder, and only after a click. The worktrees and branches of the user stay as
//! they are.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::comments::{CommentError, CommentStore, WorktreeKey};
use crate::database::DatabaseError;
use crate::git::{GitError, find_commit, read_git, set_up_with_git};
use crate::inbox::{Worktree, find_checked_out, find_main_folder, find_worktree};
use crate::pull_requests::place::is_branch_name;
use crate::pull_requests::{Code, OpenedPullRequests, PullRequest, PullRequestError, find_host};
use crate::settings::Settings;

#[derive(Debug, Error)]
pub enum SetUpError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Host(#[from] PullRequestError),
    #[error(transparent)]
    Database(#[from] DatabaseError),
    #[error(transparent)]
    Comments(#[from] CommentError),
    #[error("the repository has no remote on a host that Offleash knows")]
    NoHost,
    #[error("the branch {0} is in another copy of the repository")]
    InCopy(String),
    #[error("{0} can't be the name of a branch")]
    OddName(String),
    #[error("{} is there already, and is not a worktree for this pull request", .0.display())]
    FolderTaken(PathBuf),
    #[error("{} has changes that are not committed", .0.display())]
    NotCommitted(PathBuf),
}

pub struct ReadyToReview {
    pub worktree: Worktree,
    /// What to compare with. Null when the worktree is compared with that already.
    pub base: Option<String>,
}

/// Gets the newest code when its worktree is there already. The user's own branch opens where it is checked out.
pub fn set_up_pull_request(
    repository: &Path,
    pull_request: &PullRequest,
    data_folder: &Path,
    settings: &Settings,
) -> Result<ReadyToReview, SetUpError> {
    let (_, place) = find_host(repository, settings)?.ok_or(SetUpError::NoHost)?;
    let remote = &place.remote.name;
    let target = &pull_request.target;
    if !is_branch_name(target) {
        return Err(SetUpError::OddName(target.clone()));
    }
    let base = format!("{remote}/{target}");
    let get_target = format!("+refs/heads/{target}:refs/remotes/{base}");

    if pull_request.is_mine && !pull_request.is_from_copy {
        let own = find_checked_out(repository, &pull_request.branch, settings)?;
        if let Some(worktree) = own {
            if worktree.base == *target || worktree.base == base {
                let base = None;
                return Ok(ReadyToReview { worktree, base });
            }
            if find_commit(repository, &base).is_err() {
                fetch(repository, remote, &[&get_target])?;
            }
            let base = Some(base);
            return Ok(ReadyToReview { worktree, base });
        }
    }

    let source = pull_request.fetched_as.as_ref();
    let source = source.ok_or_else(|| SetUpError::InCopy(pull_request.branch.clone()))?;
    if !is_branch_name(source) {
        return Err(SetUpError::OddName(source.clone()));
    }
    let kept_as = format!("refs/offleash/pull/{}", pull_request.number);
    let folder = folder_for(repository, pull_request.number)?;
    let has_worktree = folder.exists();
    if has_worktree {
        expect_made_for(&folder, repository)?;
    }
    fetch(
        repository,
        remote,
        &[&format!("+{source}:{kept_as}"), &get_target],
    )?;
    if has_worktree {
        catch_up(&folder, &kept_as)?;
    } else {
        let path = folder.to_string_lossy();
        // Git can still know a worktree that the user deleted.
        set_up_with_git(
            repository,
            &["worktree", "add", "--detach", "--force", &path, &kept_as],
        )?;
    }
    remember(&folder, pull_request, data_folder)?;
    let worktree = find_worktree(&folder, settings)?;
    let base = Some(base);
    Ok(ReadyToReview { worktree, base })
}

/// Whether this is a worktree for that pull request, in which nobody works.
pub(super) fn is_made_for(code: &Code, number: u64) -> bool {
    let is_there = |folder: PathBuf| WorktreeKey::find(&folder) == WorktreeKey::find(&code.folder);
    code.branch.is_none() && folder_for(&code.folder, number).is_ok_and(is_there)
}

/// Next to the main folder. The skill for agents uses the same name.
fn folder_for(repository: &Path, number: u64) -> Result<PathBuf, GitError> {
    let main = find_main_folder(repository)?;
    let name = main.file_name().unwrap_or_default().to_string_lossy();
    Ok(main.with_file_name(format!("{name}-pr-{number}")))
}

/// Something else can have that name, and a branch in it means that someone works there.
fn expect_made_for(folder: &Path, repository: &Path) -> Result<(), SetUpError> {
    let taken = || SetUpError::FolderTaken(folder.to_owned());
    let is_root = folder.join(".git").is_file();
    let repository_of = |folder: &Path| {
        read_git(
            folder,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
    };
    if !is_root || repository_of(folder).map_err(|_| taken())? != repository_of(repository)? {
        return Err(taken());
    }
    let has_branch = read_git(folder, &["symbolic-ref", "--quiet", "HEAD"]).is_ok();
    if has_branch { Err(taken()) } else { Ok(()) }
}

fn fetch(repository: &Path, remote: &str, wanted: &[&str]) -> Result<(), GitError> {
    let fetch = [
        "fetch",
        "--no-tags",
        "--no-prune",
        "--no-recurse-submodules",
        "--no-auto-maintenance",
        // Others may be fetching at the same time.
        "--no-write-fetch-head",
        remote,
    ];
    set_up_with_git(repository, &[&fetch, wanted].concat())
}

fn catch_up(folder: &Path, commit: &str) -> Result<(), SetUpError> {
    if find_commit(folder, "HEAD")? == find_commit(folder, commit)? {
        return Ok(());
    }
    if !read_git(folder, &["status", "--porcelain"])?.is_empty() {
        return Err(SetUpError::NotCommitted(folder.to_owned()));
    }
    Ok(set_up_with_git(folder, &["reset", "--keep", commit])?)
}

/// Someone else's work needs a yes before anything of it runs, and comments on it wait for the end of the review.
fn remember(
    folder: &Path,
    pull_request: &PullRequest,
    data_folder: &Path,
) -> Result<(), SetUpError> {
    let not_found = || GitError::NotAWorktree(folder.to_owned());
    let worktree = WorktreeKey::find(folder).ok_or_else(not_found)?;
    if !pull_request.is_mine {
        let mut comments = CommentStore::open(data_folder)?;
        comments.start_pull_request_review(&worktree, &pull_request.link)?;
    }
    Ok(OpenedPullRequests::open(data_folder)?.save(&worktree, &pull_request.link)?)
}
