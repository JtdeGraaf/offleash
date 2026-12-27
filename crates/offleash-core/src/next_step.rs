//! What to do next with the work in a worktree. The inbox is in this order.

use std::time::{Duration, SystemTime};

use crate::change_size::ChangeSize;
use crate::comments::{CommentCounts, WaitsForUser};
use crate::inbox::Worktree;
use crate::reviewed::Progress;
use crate::sessions::SessionStatus;

/// What needs the user most comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NextStep {
    /// A question or an answer, or comments that are not sent yet.
    NeedsYou,
    ReadyToReview,
    /// It is still at work, or has comments to do.
    WithAgent,
    Nothing,
}

/// How far the work in a worktree is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Standing {
    pub comments: CommentCounts,
    /// Null when no session opened the review, or when it is not known what it does.
    pub session: Option<SessionStatus>,
    /// With when it was on screen. Null for a review that never was.
    pub progress: Option<(Progress, SystemTime)>,
    /// Null when it is not known.
    pub size: Option<ChangeSize>,
}

impl Standing {
    pub fn next_step(&self, worktree: &Worktree) -> NextStep {
        let counts = self.comments;
        if counts.waits_for_user() != WaitsForUser::No || counts.held > 0 {
            return NextStep::NeedsYou;
        }
        if self.session == Some(SessionStatus::Working) || counts.waiting > 0 {
            return NextStep::WithAgent;
        }
        if self.has_something_to_read(worktree) {
            return NextStep::ReadyToReview;
        }
        NextStep::Nothing
    }

    /// Whether something changed after the review was last on screen.
    pub fn has_changed_since(&self, worktree: &Worktree) -> bool {
        let Some((_, seen_at)) = self.progress else {
            return false;
        };
        // It is saved in whole seconds.
        let seen_until = seen_at + Duration::from_secs(1);
        let last_change = worktree.last_change;
        last_change.is_some_and(|change| change > seen_until)
    }

    fn has_something_to_read(&self, worktree: &Worktree) -> bool {
        // Whatever was read before is gone again.
        if self.size.is_some_and(|size| size.files == 0) {
            return false;
        }
        match self.progress {
            Some((progress, _)) if !self.has_changed_since(worktree) => {
                progress.reviewed < progress.files
            }
            // One that can't be counted should not look as if it is done.
            Some(_) | None => true,
        }
    }
}
