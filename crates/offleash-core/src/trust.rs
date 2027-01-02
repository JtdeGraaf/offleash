//! Whether other programs may open the files of a review. A file can be made to attack the program that opens it, so the
//! user decides for each repository, and again for work of others.
//!
//! This stops mistakes. It can't see that someone committed with the email of the user.

use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::comments::{CommentError, CommentStore, WorktreeKey};
use crate::git::{GitError, read_git};
use crate::settings::{Settings, SettingsFile};
use crate::stacks::find_main_commit;
use crate::version::Compared;

#[derive(Debug, Error)]
pub enum TrustError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Comments(#[from] CommentError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    Given,
    /// The user can trust the repository, or only this review.
    NotGiven,
    /// The user can only trust this review, also in a repository they trust.
    WorkOfOthers,
}

pub fn find_trust(code: Compared, data_folder: &Path) -> Result<Trust, TrustError> {
    // As they are now: the user can have taken trust back while a review is open.
    let settings = SettingsFile::in_folder(data_folder).read_or_defaults();
    if is_pull_request_of_others(code.root, data_folder)? || has_work_of_others(code, &settings)? {
        return Ok(Trust::WorkOfOthers);
    }
    let repository = find_repository(code.root)?;
    let trusted = &settings.rendering.trusted_repositories;
    let is_trusted = trusted.iter().any(|folder| is_at(folder, &repository));
    Ok(if is_trusted {
        Trust::Given
    } else {
        Trust::NotGiven
    })
}

/// What the user has to say yes to first. Asked each time, because others can add work to a review while it is open.
pub(crate) fn find_missing_trust(
    code: Compared,
    data_folder: &Path,
    allowed: Option<Trust>,
) -> Result<Option<Trust>, TrustError> {
    let trust = find_trust(code, data_folder)?;
    Ok(needs_yes(trust, allowed).then_some(trust))
}

pub(crate) fn needs_yes(trust: Trust, allowed: Option<Trust>) -> bool {
    trust != Trust::Given && allowed != Some(trust)
}

/// Whether the user means this repository, which comes from `find_repository`.
pub(crate) fn is_at(folder: &Path, repository: &Path) -> bool {
    fs::canonicalize(folder).is_ok_and(|folder| folder == repository)
}

/// The same folder for all worktrees of a repository, so trust counts for each of them.
pub fn find_repository(root: &Path) -> Result<PathBuf, GitError> {
    let shared = read_git(root, &["rev-parse", "--git-common-dir"])?;
    let shared = fs::canonicalize(root.join(shared.trim_end()))
        .map_err(|_| GitError::NotAWorktree(root.to_owned()))?;
    match shared.parent() {
        Some(folder) if shared.ends_with(".git") => Ok(folder.to_owned()),
        _ => Ok(shared),
    }
}

fn is_pull_request_of_others(root: &Path, data_folder: &Path) -> Result<bool, TrustError> {
    let worktree = WorktreeKey::find(root).ok_or_else(|| GitError::NotAWorktree(root.into()))?;
    let comments = CommentStore::open(data_folder).map_err(CommentError::from)?;
    Ok(comments.pull_request_of(&worktree)?.is_some())
}

/// Everything counts that is not in the main branch yet, because all of it runs: also the branches below this one, and the
/// version from before. True when there is no telling who wrote it.
fn has_work_of_others(code: Compared, settings: &Settings) -> Result<bool, GitError> {
    let Some(start) = code.find_start()? else {
        return Ok(true);
    };
    let main = find_main_commit(code.root, settings);
    let not_in_main = main.map(|main| format!("^{main}"));
    let mut arguments = vec!["log", "--no-show-signature", "--format=%ae"];
    arguments.extend([code.version.tip(), &start]);
    arguments.extend(not_in_main.as_deref());
    let authors = read_git(code.root, &arguments)?;
    if authors.is_empty() {
        return Ok(false);
    }
    let Some(own) = find_own_email(code.root)? else {
        return Ok(true);
    };
    let mut authors = authors.lines();
    Ok(authors.any(|author| !author.eq_ignore_ascii_case(&own)))
}

fn find_own_email(root: &Path) -> Result<Option<String>, GitError> {
    match read_git(root, &["config", "--get-regexp", r"^user\.email$"]) {
        // The last one counts.
        Ok(known) => Ok(known
            .lines()
            .last()
            .and_then(|line| line.split_once(' '))
            .map(|(_, email)| email.to_owned())),
        // Git says nothing when there is none.
        Err(GitError::Failed(reason)) if reason.is_empty() => Ok(None),
        Err(error) => Err(error),
    }
}
