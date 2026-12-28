//! Which review to go to after this one: what needs the user first, and then what is ready to review.

use std::cmp::Reverse;
use std::path::Path;
use std::time::SystemTime;

use thiserror::Error;

use crate::change_size::read_change_size;
use crate::comments::{CommentError, CommentStore, WaitsForUser, WorktreeKey, find_next_answer};
use crate::database::DatabaseError;
use crate::inbox::{Worktree, find_worktree, group_by_ticket, read_all_worktrees};
use crate::next_step::NextStep;
use crate::saved_reviews::SavedReviews;
use crate::settings::{Settings, SettingsError, SettingsFile};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextReview {
    pub worktree: Worktree,
    /// The question or answer to go to. Null when there is none.
    pub comment: Option<i64>,
}

impl NextReview {
    fn without_comment(worktree: &Worktree) -> Self {
        Self {
            worktree: worktree.clone(),
            comment: None,
        }
    }
}

#[derive(Debug, Error)]
pub enum NextReviewError {
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Comments(#[from] CommentError),
}

impl From<DatabaseError> for NextReviewError {
    fn from(error: DatabaseError) -> Self {
        Self::Comments(error.into())
    }
}

/// `current` is the review on screen, which is never the next one. Null when nothing else is left to do.
///
/// It goes on after the one on screen: through all that wait for the user, then through all that are ready, and then
/// it starts again. After a review that is done comes the first that waits for the user.
pub fn find_next_review(
    data_folder: &Path,
    current: Option<&Path>,
) -> Result<Option<NextReview>, NextReviewError> {
    let settings = SettingsFile::in_folder(data_folder).read()?;
    let comments = CommentStore::open(data_folder)?;
    let reviews = SavedReviews::read(data_folder);
    let is_current = |worktree: &Worktree| {
        let key = WorktreeKey::find(&worktree.path);
        current.is_some_and(|current| key == WorktreeKey::find(current))
    };

    let waiting = list_waiting(&reviews, &settings);
    let here = waiting.iter().position(is_current);
    let after = match here {
        Some(here) => here + 1,
        None if current.is_none() => 0,
        None => waiting.len(),
    };
    // All other worktrees take longer to read.
    if let Some(next) = waiting.get(after) {
        return open_at_comment(next, &comments).map(Some);
    }

    let others = list_active(&settings);
    let is_ready = |worktree: &&Worktree| is_ready(worktree, &reviews, &settings);
    let current_ready = others
        .iter()
        .position(|one| is_current(one) && is_ready(&one));
    let (sooner, later) = match (here, current_ready) {
        (Some(_), _) => (&others[..], &[][..]),
        (None, Some(current)) => (&others[current + 1..], &others[..current]),
        (None, None) => (&[][..], &others[..]),
    };
    if let Some(next) = sooner.iter().find(is_ready) {
        return Ok(Some(NextReview::without_comment(next)));
    }
    if let Some(next) = waiting[..here.unwrap_or(waiting.len())].first() {
        return open_at_comment(next, &comments).map(Some);
    }
    let next = later.iter().find(is_ready);
    Ok(next.map(NextReview::without_comment))
}

/// Questions first, and the latest work before older. One that can't be read is left out.
fn list_waiting(reviews: &SavedReviews, settings: &Settings) -> Vec<Worktree> {
    let worktrees = reviews.folders_with_comments();
    let worktrees = worktrees.filter_map(|folder| find_worktree(folder, settings).ok());
    let mut waiting: Vec<(WaitsForUser, Worktree)> = worktrees
        .filter_map(|worktree| {
            let standing = reviews.of(&worktree)?.standing(None, false);
            let needs_user = standing.next_step(&worktree) == NextStep::NeedsYou;
            needs_user.then(|| (standing.comments.waits_for_user(), worktree))
        })
        .collect();
    waiting.sort_by_key(|(waits, worktree)| (*waits, Reverse(worktree.last_change)));
    waiting.into_iter().map(|(_, worktree)| worktree).collect()
}

/// In the order of the inbox, which tells which repositories can't be read.
fn list_active(settings: &Settings) -> Vec<Worktree> {
    let now = SystemTime::now();
    let (worktrees, _) = read_all_worktrees(settings);
    let entries = group_by_ticket(worktrees).into_iter();
    entries
        .flat_map(|entry| entry.worktrees)
        .filter(|worktree| worktree.is_active(now, settings.active_days))
        .collect()
}

fn is_ready(worktree: &Worktree, reviews: &SavedReviews, settings: &Settings) -> bool {
    let Some(review) = reviews.of(worktree) else {
        return false;
    };
    let step = |size| review.standing(size, false).next_step(worktree);
    // Counting takes the most time, so only when it can still make a difference.
    step(None) == NextStep::ReadyToReview && {
        let size = read_change_size(&worktree.path, &worktree.base, settings).ok();
        step(size) == NextStep::ReadyToReview
    }
}

fn open_at_comment(
    worktree: &Worktree,
    comments: &CommentStore,
) -> Result<NextReview, NextReviewError> {
    let key = WorktreeKey::find(&worktree.path);
    let all = key.map(|key| comments.read(&key)).transpose()?;
    Ok(NextReview {
        worktree: worktree.clone(),
        comment: find_next_answer(&all.unwrap_or_default(), None),
    })
}
