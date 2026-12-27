//! Notices what agents did while the user was looking somewhere else.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::comments::{CommentCounts, CommentError, CommentStore, WorktreeKey};
use crate::sessions::{LinkedSession, SessionStatus, Sessions};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct News {
    pub worktree: WorktreeKey,
    /// What the session calls itself.
    pub session: Option<String>,
    pub kind: NewsKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewsKind {
    /// How many answers ask for a decision.
    NeedsUser(usize),
    /// How many answers the user can look at.
    Answered(usize),
    Stopped,
}

/// Every review that a session or a comment belongs to, as it was the last time.
pub struct NewsReader {
    sessions: Sessions,
    comments: CommentStore,
    /// Null until the first time, because what happened before that is no news.
    known: Option<HashMap<WorktreeKey, Known>>,
    version: Option<i64>,
}

#[derive(Default, Clone, Copy)]
struct Known {
    counts: CommentCounts,
    /// Null when it is not working.
    working_since: Option<Instant>,
}

impl NewsReader {
    pub fn open(data_folder: &Path) -> Result<Self, CommentError> {
        Ok(Self {
            sessions: Sessions::open(data_folder)?,
            comments: CommentStore::open(data_folder)?,
            known: None,
            version: None,
        })
    }

    /// An agent that worked for less than `shortest_work` is usually talking with the user, so that it stopped is no
    /// news.
    pub fn read(&mut self, shortest_work: Duration) -> Result<Vec<News>, CommentError> {
        let version = self.sessions.version()?;
        if self.version == Some(version) {
            return Ok(Vec::new());
        }
        let mut sessions = self.sessions.by_worktree()?;
        let counts = self.comments.count_by_worktree()?;
        let mut worktrees: Vec<WorktreeKey> = counts.keys().cloned().collect();
        worktrees.extend(
            sessions
                .keys()
                .filter(|key| !counts.contains_key(key))
                .cloned(),
        );

        let before = self.known.take();
        let (mut known, mut news) = (HashMap::new(), Vec::new());
        for worktree in worktrees {
            let session = sessions.remove(&worktree);
            let counts = counts.get(&worktree).copied().unwrap_or_default();
            let status = session.as_ref().and_then(|session| session.status);
            let last = before.as_ref().map(|before| before.get(&worktree).copied());
            let last = last.map(Option::unwrap_or_default);
            let kind = last.and_then(|last| last.news(status, counts, shortest_work));
            if let Some(kind) = kind {
                news.push(News {
                    worktree: worktree.clone(),
                    session: session.and_then(|session: LinkedSession| session.name),
                    kind,
                });
            }
            known.insert(
                worktree,
                Known::now(last.unwrap_or_default(), status, counts),
            );
        }
        self.known = Some(known);
        self.version = Some(version);
        Ok(news)
    }
}

impl Known {
    /// While it works, new answers are kept for when it stops. Then they are told all at once.
    fn now(last: Self, status: Option<SessionStatus>, counts: CommentCounts) -> Self {
        if status != Some(SessionStatus::Working) {
            return Self {
                counts,
                working_since: None,
            };
        }
        // The user can close some of them in the meantime.
        let answered = counts.answered.min(last.counts.answered);
        let needs_user = counts.needs_user.min(last.counts.needs_user);
        Self {
            counts: CommentCounts {
                answered,
                needs_user,
                ..counts
            },
            working_since: last.working_since.or_else(|| Some(Instant::now())),
        }
    }

    fn news(
        &self,
        status: Option<SessionStatus>,
        counts: CommentCounts,
        shortest_work: Duration,
    ) -> Option<NewsKind> {
        if status == Some(SessionStatus::Working) {
            return None;
        }
        if counts.needs_user > self.counts.needs_user {
            return Some(NewsKind::NeedsUser(counts.needs_user));
        }
        if counts.answered > self.counts.answered {
            return Some(NewsKind::Answered(counts.answered));
        }
        // The user closed it, so they know.
        if status == Some(SessionStatus::Closed) {
            return None;
        }
        let worked = self.working_since?.elapsed();
        (worked >= shortest_work).then_some(NewsKind::Stopped)
    }
}
