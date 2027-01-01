//! Puts the code of a pull request in a worktree of its own. Besides `updates.rs`, this is the only place where Offleash
//! changes something outside its own data folder, and only after a click. The worktrees and branches of the user stay as
//! they are.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::comments::{CommentError, CommentStore, WorktreeKey};
use crate::database::DatabaseError;
use crate::git::{GitError, find_commit, read_git, set_up_with_git};
use crate::inbox::{Worktree, find_checked_out, find_main_folder, find_worktree};
use crate::pull_requests::place::{Place, is_branch_name};
use crate::pull_requests::{Code, OpenedPullRequests, PullRequest, PullRequestError, find_host};
use crate::settings::Settings;

/// What git keeps while someone is in the middle of something.
const UNFINISHED: [&str; 6] = [
    "rebase-merge",
    "rebase-apply",
    "BISECT_LOG",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
];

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
    #[error("{} has commits that are on no branch", .0.display())]
    OwnCommits(PathBuf),
    #[error("{} is in the middle of a rebase, merge or search", .0.display())]
    Unfinished(PathBuf),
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

    if pull_request.is_mine && !pull_request.is_from_copy {
        let own = find_checked_out(repository, &pull_request.branch, settings)?;
        if let Some(worktree) = own {
            if worktree.base == *target || worktree.base == base {
                let base = None;
                return Ok(ReadyToReview { worktree, base });
            }
            if find_commit(repository, &base).is_err() {
                fetch(repository, remote, &[&get_target(remote, target)])?;
            }
            let base = Some(base);
            return Ok(ReadyToReview { worktree, base });
        }
    }

    let folder = folder_for(repository, pull_request.number)?;
    let has_worktree = folder.exists();
    if has_worktree {
        expect_made_for(&folder, repository)?;
    }
    let fetched = fetch_pull_request(repository, &place, pull_request)?;
    if !has_worktree {
        let path = folder.to_string_lossy();
        // Git can still know a worktree that the user deleted.
        let add = ["worktree", "add", "--detach", "--no-checkout", "--force"];
        set_up_with_git(repository, &[&add[..], &[&path, &fetched]].concat())?;
    }
    // Before its code is there. When something goes wrong later, it still counts as someone else's.
    remember(&folder, pull_request, data_folder)?;
    move_to(&folder, pull_request.number, &fetched)?;
    let worktree = find_worktree(&folder, settings)?;
    let base = Some(base);
    Ok(ReadyToReview { worktree, base })
}

/// In the worktree that was made for it, also when its branch is checked out somewhere else.
pub fn get_newest_commits(
    folder: &Path,
    pull_request: &PullRequest,
    settings: &Settings,
) -> Result<(), SetUpError> {
    let (_, place) = find_host(folder, settings)?.ok_or(SetUpError::NoHost)?;
    expect_made_for(folder, folder)?;
    let fetched = fetch_pull_request(folder, &place, pull_request)?;
    move_to(folder, pull_request.number, &fetched)
}

/// Gives the name under which git now has the newest commit.
fn fetch_pull_request(
    repository: &Path,
    place: &Place,
    pull_request: &PullRequest,
) -> Result<String, SetUpError> {
    let source = pull_request.fetched_as.as_ref();
    let source = source.ok_or_else(|| SetUpError::InCopy(pull_request.branch.clone()))?;
    for name in [source, &pull_request.target] {
        if !is_branch_name(name) {
            return Err(SetUpError::OddName(name.clone()));
        }
    }
    let fetched = format!("refs/offleash/fetched/{}", pull_request.number);
    let get_source = format!("+{source}:{fetched}");
    let remote = &place.remote.name;
    let get_target = get_target(remote, &pull_request.target);
    fetch(repository, remote, &[&get_source, &get_target])?;
    Ok(fetched)
}

fn get_target(remote: &str, target: &str) -> String {
    format!("+refs/heads/{target}:refs/remotes/{remote}/{target}")
}

/// Whether this is a worktree for that pull request, in which nobody works.
pub(super) fn is_made_for(code: &Code, number: u64) -> bool {
    let is_there = |folder: PathBuf| WorktreeKey::find(&folder) == WorktreeKey::find(&code.folder);
    code.branch.is_none() && folder_for(&code.folder, number).is_ok_and(is_there)
}

/// Whether the code of its last commit is here already, so there is nothing new to look at.
pub fn has_newest_code(repository: &Path, pull_request: &PullRequest) -> bool {
    let Ok(folder) = folder_for(repository, pull_request.number) else {
        return false;
    };
    let is_there = folder.join(".git").exists();
    let shown = is_there
        .then(|| find_commit(&folder, "HEAD").ok())
        .flatten();
    shown.is_some_and(|shown| shown.starts_with(&pull_request.head_commit))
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

/// Puts the worktree on the commit that was fetched. Refuses when that would lose anything someone made there.
fn move_to(folder: &Path, number: u64, fetched: &str) -> Result<(), SetUpError> {
    let state = read_git(
        folder,
        &["rev-parse", "--path-format=absolute", "--git-dir"],
    )?;
    let state = Path::new(state.trim_end());
    let newest = find_commit(folder, fetched)?;
    // Without this file, nothing was ever put in the folder.
    if state.join("index").exists() {
        if find_commit(folder, "HEAD")? != newest {
            if UNFINISHED.iter().any(|name| state.join(name).exists()) {
                return Err(SetUpError::Unfinished(folder.to_owned()));
            }
            let has_own = ["for-each-ref", "--count=1", "--contains", "HEAD"];
            if read_git(folder, &has_own)?.is_empty() {
                let has_newest = ["for-each-ref", "--merged", "HEAD", fetched];
                return if read_git(folder, &has_newest)?.is_empty() {
                    Err(SetUpError::OwnCommits(folder.to_owned()))
                } else {
                    Ok(())
                };
            }
            if !read_git(folder, &["status", "--porcelain"])?.is_empty() {
                return Err(SetUpError::NotCommitted(folder.to_owned()));
            }
            check_out(folder, &newest)?;
        }
    } else {
        check_out(folder, &newest)?;
    }
    // Only now, so the commit that the worktree was on keeps a name until it has left it.
    let shown = format!("refs/offleash/pull/{number}");
    Ok(set_up_with_git(folder, &["update-ref", &shown, &newest])?)
}

/// Git writes over a file that it ignores without a word, such as one with secrets, unless it is told not to.
fn check_out(folder: &Path, commit: &str) -> Result<(), GitError> {
    let check_out = ["checkout", "--quiet", "--detach", "--no-overwrite-ignore"];
    set_up_with_git(folder, &[&check_out[..], &[commit, "--"]].concat())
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
