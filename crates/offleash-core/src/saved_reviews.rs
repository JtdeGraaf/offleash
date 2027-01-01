//! What is saved about the reviews of all worktrees.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::SystemTime;

use crate::change_size::ChangeSize;
use crate::comments::{CommentCounts, CommentStore, WorktreeKey};
use crate::inbox::Worktree;
use crate::next_step::Standing;
use crate::pull_requests::OpenedPullRequests;
use crate::reviewed::{Progress, ProgressByBranch, read_progress};
use crate::sessions::{LinkedSession, Sessions};

/// What the user did with a worktree.
#[derive(Debug, Clone)]
pub struct ReviewSoFar {
    /// The AI session that opened it.
    pub session: Option<LinkedSession>,
    /// It is someone else's pull request.
    pub is_someone_elses: bool,
    /// The link of the pull request that Offleash made the worktree for. Null for any other worktree.
    pub pull_request: Option<String>,
    pub comments: CommentCounts,
    /// With when it was on screen. Null for one that never was.
    pub progress: Option<(Progress, SystemTime)>,
}

#[derive(Default)]
pub struct SavedReviews {
    comments: HashMap<WorktreeKey, CommentCounts>,
    others_pull_requests: HashSet<WorktreeKey>,
    opened_pull_requests: HashMap<WorktreeKey, String>,
    progress: ProgressByBranch,
    sessions: HashMap<WorktreeKey, LinkedSession>,
}

impl SavedReviews {
    /// What can't be read is told about when the worktree is opened.
    pub fn read(data_folder: &Path) -> Self {
        let comments = CommentStore::open(data_folder).ok();
        let comments = comments.as_ref();
        Self {
            comments: comments
                .and_then(|store| store.count_by_worktree().ok())
                .unwrap_or_default(),
            others_pull_requests: comments
                .and_then(|store| store.read_pull_request_reviews().ok())
                .unwrap_or_default(),
            opened_pull_requests: OpenedPullRequests::open(data_folder)
                .and_then(|opened| opened.links())
                .unwrap_or_default(),
            progress: read_progress(data_folder).unwrap_or_default(),
            sessions: Sessions::open(data_folder)
                .and_then(|sessions| sessions.by_worktree())
                .unwrap_or_default(),
        }
    }

    /// Also in repositories that are not in the inbox. The comments stay when a worktree is deleted.
    pub(crate) fn folders_with_comments(&self) -> impl Iterator<Item = &Path> {
        let folders = self.comments.keys().map(WorktreeKey::folder);
        folders.filter(|folder| folder.is_dir())
    }

    pub fn of(&self, worktree: &Worktree) -> Option<ReviewSoFar> {
        let key = WorktreeKey::find(&worktree.path)?;
        let comments = self.comments.get(&key).copied().unwrap_or_default();
        let branch = worktree.branch.clone().unwrap_or_default();
        Some(ReviewSoFar {
            session: self.sessions.get(&key).cloned(),
            is_someone_elses: self.others_pull_requests.contains(&key),
            pull_request: self.opened_pull_requests.get(&key).cloned(),
            comments,
            progress: self.progress.get(&(key, branch)).copied(),
        })
    }
}

impl ReviewSoFar {
    /// `size` is null when it is not known.
    pub fn standing(&self, size: Option<ChangeSize>, is_old: bool) -> Standing {
        Standing {
            comments: self.comments,
            session: self.session.as_ref().and_then(|session| session.status),
            progress: self.progress,
            size,
            is_old,
        }
    }
}
