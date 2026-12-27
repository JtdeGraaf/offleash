//! Which review to go to after this one: what needs the user first, and then what is ready to review.

use std::path::Path;
use std::time::SystemTime;

use thiserror::Error;

use crate::change_size::read_change_size;
use crate::comments::{CommentError, CommentStore, WorktreeKey};
use crate::database::DatabaseError;
use crate::git::GitError;
use crate::inbox::{Worktree, find_worktree, group_by_ticket, read_all_worktrees};
use crate::next_step::NextStep;
use crate::saved_reviews::SavedReviews;
use crate::settings::{Settings, SettingsError, SettingsFile};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextReview {
    pub worktree: Worktree,
    /// What the user is waited for. Null for a review that is only ready.
    pub comment: Option<i64>,
}

#[derive(Debug, Error)]
pub enum NextReviewError {
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Comments(#[from] CommentError),
    #[error(transparent)]
    Git(#[from] GitError),
}

impl From<DatabaseError> for NextReviewError {
    fn from(error: DatabaseError) -> Self {
        Self::Comments(error.into())
    }
}

/// `current` is the review on screen, which is never the next one. Null when nothing else is left to do.
pub fn find_next_review(
    data_folder: &Path,
    current: Option<&Path>,
) -> Result<Option<NextReview>, NextReviewError> {
    let settings = SettingsFile::in_folder(data_folder).read()?;
    let comments = CommentStore::open(data_folder)?;
    let current = current.and_then(WorktreeKey::find);

    let waiting = comments.list_waiting_for_user()?;
    let here = waiting.iter().position(|key| Some(key) == current.as_ref());
    let after = here.map_or(0, |here| here + 1);
    if let Some(next) = waiting.get(after) {
        return open_at_comment(next, &comments, &settings).map(Some);
    }
    if let Some(worktree) = find_ready(data_folder, &settings, current.as_ref()) {
        return Ok(Some(NextReview {
            worktree,
            comment: None,
        }));
    }
    let first = waiting.first().filter(|key| Some(*key) != current.as_ref());
    first
        .map(|key| open_at_comment(key, &comments, &settings))
        .transpose()
}

fn open_at_comment(
    key: &WorktreeKey,
    comments: &CommentStore,
    settings: &Settings,
) -> Result<NextReview, NextReviewError> {
    let answered = comments.read(key)?.into_iter();
    let answered = answered.filter(|comment| comment.handled_at.is_some());
    let first = answered.min_by_key(|comment| (!comment.needs_user, comment.id));
    Ok(NextReview {
        worktree: find_worktree(key.folder(), settings)?,
        comment: first.map(|comment| comment.id),
    })
}

/// The one after `current` in the order of the inbox, or else the first.
fn find_ready(
    data_folder: &Path,
    settings: &Settings,
    current: Option<&WorktreeKey>,
) -> Option<Worktree> {
    let reviews = SavedReviews::read(data_folder);
    let now = SystemTime::now();
    // The inbox tells which repositories can't be read.
    let (worktrees, _) = read_all_worktrees(settings);
    let is_ready = |worktree: &Worktree| {
        let Some(review) = reviews.of(worktree) else {
            return false;
        };
        let size = read_change_size(&worktree.path, &worktree.base, settings).ok();
        worktree.is_active(now, settings.active_days)
            && review.standing(size).next_step(worktree) == NextStep::ReadyToReview
    };
    let is_current = |worktree: &Worktree| {
        current.is_some() && WorktreeKey::find(&worktree.path).as_ref() == current
    };
    let entries = group_by_ticket(worktrees).into_iter();
    let mut worktrees: Vec<Worktree> = entries.flat_map(|entry| entry.worktrees).collect();
    if let Some(here) = worktrees.iter().position(is_current) {
        worktrees.rotate_left(here);
        worktrees.remove(0);
    }
    worktrees.into_iter().find(is_ready)
}
