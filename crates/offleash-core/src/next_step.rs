//! What to do next with the work in a worktree. The inbox is in this order.

use std::time::{Duration, SystemTime};

use crate::change_size::ChangeSize;
use crate::comments::CommentCounts;
use crate::inbox::Worktree;
use crate::reviewed::Progress;
use crate::sessions::SessionStatus;

/// What needs the user most comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NextStep {
    /// A question or an answer, comments that are not sent yet, an agent that has to be told to go on, or a
    /// conflict it left.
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
    /// Nothing happened in it for days, so only its comments can still need the user.
    pub is_old: bool,
}

impl Standing {
    pub fn next_step(&self, worktree: &Worktree) -> NextStep {
        let counts = self.comments;
        if counts.needs_user_now() {
            return NextStep::NeedsYou;
        }
        if self.session == Some(SessionStatus::Working) {
            return NextStep::WithAgent;
        }
        // The agent stopped halfway.
        if worktree.conflicts() > 0 {
            return NextStep::NeedsYou;
        }
        // A comment on one file is no reason to leave the others unread.
        if self.has_something_to_read(worktree) {
            return NextStep::ReadyToReview;
        }
        match counts.waiting {
            0 => NextStep::Nothing,
            _ if self.has_to_wake_agent() => NextStep::NeedsYou,
            _ => NextStep::WithAgent,
        }
    }

    /// Comments wait for an agent that only the user can make go on.
    pub fn has_to_wake_agent(&self) -> bool {
        let is_away = matches!(
            self.session,
            Some(SessionStatus::Stopped | SessionStatus::Closed)
        );
        is_away && self.comments.waiting > 0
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
        // Whatever was read before can be gone again.
        if self.is_old || self.size.is_some_and(|size| size.files == 0) {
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
