use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, Row, TransactionBehavior, params};
use thiserror::Error;

use crate::database::{DatabaseError, check_version, open_database, read_version};

#[derive(Debug, Error)]
pub enum CommentError {
    #[error(transparent)]
    Database(#[from] DatabaseError),
    #[error("there is no open comment {0} in this worktree")]
    NotFound(i64),
}

impl From<rusqlite::Error> for CommentError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The code as it was, for a comment on a removed line.
    Old,
    New,
}

/// Exactly which line a comment is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentPlace {
    pub path: String,
    pub side: Side,
    pub line: usize,
    /// The text of that line, to find it back after edits.
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: i64,
    /// The last commit in the code it was written on.
    pub commit: String,
    /// The branch it is about. Null when a commit was checked out, or when an older Offleash saved it.
    pub branch: Option<String>,
    pub place: CommentPlace,
    pub text: String,
    pub written_at: SystemTime,
    /// When an agent saw it.
    pub sent_at: Option<SystemTime>,
    pub handled_at: Option<SystemTime>,
    /// What an agent says it did about it. Null while the comment is open.
    pub answer: Option<String>,
    /// The user is finished with it.
    pub is_closed: bool,
}

/// The comments on one worktree the user is not finished with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommentCounts {
    pub waiting: usize,
    pub answered: usize,
}

/// A worktree as comments know it: the same for every way to write its path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WorktreeKey(String);

impl WorktreeKey {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// The worktree that `folder` is in. Null outside a worktree.
    pub fn find(folder: &Path) -> Option<Self> {
        let folder = fs::canonicalize(folder).ok()?;
        let root = folder
            .ancestors()
            .find(|folder| folder.join(".git").exists())?;
        Some(Self(root.to_string_lossy().into_owned()))
    }
}

/// The comments of all worktrees, in the app's own data folder.
pub struct CommentStore(Connection);

impl CommentStore {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    /// `branch` is null when a commit is checked out.
    pub fn add(
        &self,
        worktree: &WorktreeKey,
        commit: &str,
        branch: Option<&str>,
        place: &CommentPlace,
        text: &str,
    ) -> Result<(), CommentError> {
        self.to_change()?.execute(
            "INSERT INTO comments (worktree, commit_id, path, side, line, code, text, created_at, branch)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                worktree.0,
                commit,
                place.path,
                side_name(place.side),
                place.line as i64,
                place.code,
                text,
                seconds_now(),
                branch
            ],
        )?;
        Ok(())
    }

    /// Everything the user has not closed, oldest first.
    pub fn read(&self, worktree: &WorktreeKey) -> Result<Vec<Comment>, CommentError> {
        self.select(worktree, "closed_at IS NULL")
    }

    /// Everything, also what the user closed, oldest first.
    pub fn read_all(&self, worktree: &WorktreeKey) -> Result<Vec<Comment>, CommentError> {
        self.select(worktree, "TRUE")
    }

    pub fn count_by_worktree(&self) -> Result<HashMap<WorktreeKey, CommentCounts>, CommentError> {
        let counts = self
            .0
            .prepare(
                "SELECT worktree, sum(handled_at IS NULL), sum(handled_at IS NOT NULL)
                 FROM comments WHERE closed_at IS NULL GROUP BY worktree",
            )?
            .query_map([], |row| {
                let count = |column| row.get::<_, i64>(column).map(|count| count as usize);
                let counts = CommentCounts {
                    waiting: count(1)?,
                    answered: count(2)?,
                };
                Ok((WorktreeKey(row.get(0)?), counts))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(counts)
    }

    /// What an agent still has to do.
    pub fn read_open(&self, worktree: &WorktreeKey) -> Result<Vec<Comment>, CommentError> {
        self.select(worktree, "closed_at IS NULL AND handled_at IS NULL")
    }

    /// Open comments no agent has seen yet, which count as seen from now on. `take` says how many.
    pub fn take_unsent(
        &mut self,
        worktree: &WorktreeKey,
        take: impl FnOnce(&[Comment]) -> usize,
    ) -> Result<Vec<Comment>, CommentError> {
        check_version(&self.0)?;
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut comments = select(
            &transaction,
            worktree,
            "closed_at IS NULL AND handled_at IS NULL AND sent_at IS NULL",
        )?;
        comments.truncate(take(&comments));
        for comment in &comments {
            transaction.execute(
                "UPDATE comments SET sent_at = ?2 WHERE id = ?1",
                params![comment.id, seconds_now()],
            )?;
        }
        transaction.commit()?;
        Ok(comments)
    }

    /// An agent says it is done, and what it did.
    pub fn resolve(
        &self,
        worktree: &WorktreeKey,
        id: i64,
        answer: &str,
    ) -> Result<(), CommentError> {
        let count = self.to_change()?.execute(
            "UPDATE comments SET handled_at = ?3, sent_at = coalesce(sent_at, ?3), answer = ?4
             WHERE id = ?1 AND worktree = ?2 AND closed_at IS NULL AND handled_at IS NULL",
            params![id, worktree.0, seconds_now(), answer],
        )?;
        if count == 0 {
            return Err(CommentError::NotFound(id));
        }
        Ok(())
    }

    /// The user wants it done after all, so an agent gets it again.
    pub fn reopen(&self, id: i64) -> Result<(), CommentError> {
        self.to_change()?.execute(
            "UPDATE comments SET handled_at = NULL, sent_at = NULL, answer = NULL WHERE id = ?1",
            [id],
        )?;
        Ok(())
    }

    /// The user is finished with it. It stays in the database.
    pub fn close(&self, id: i64) -> Result<(), CommentError> {
        self.to_change()?.execute(
            "UPDATE comments SET closed_at = ?2 WHERE id = ?1",
            params![id, seconds_now()],
        )?;
        Ok(())
    }

    pub fn undo_close(&self, id: i64) -> Result<(), CommentError> {
        self.to_change()?
            .execute("UPDATE comments SET closed_at = NULL WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn move_to_line(&self, id: i64, line: usize) -> Result<(), CommentError> {
        self.to_change()?.execute(
            "UPDATE comments SET line = ?2 WHERE id = ?1",
            params![id, line as i64],
        )?;
        Ok(())
    }

    /// A number that changes when an AI tool saved something.
    pub fn version(&self) -> Result<i64, DatabaseError> {
        read_version(&self.0)
    }

    fn to_change(&self) -> Result<&Connection, DatabaseError> {
        check_version(&self.0)?;
        Ok(&self.0)
    }

    fn select(
        &self,
        worktree: &WorktreeKey,
        condition: &str,
    ) -> Result<Vec<Comment>, CommentError> {
        Ok(select(&self.0, worktree, condition)?)
    }
}

fn select(
    connection: &Connection,
    worktree: &WorktreeKey,
    condition: &str,
) -> rusqlite::Result<Vec<Comment>> {
    connection
        .prepare(&format!(
            "SELECT id, path, side, line, code, text, created_at, sent_at, handled_at,
                    answer, commit_id, closed_at IS NOT NULL, branch
             FROM comments WHERE worktree = ?1 AND {condition} ORDER BY id"
        ))?
        .query_map([&worktree.0], read_comment)?
        .collect()
}

fn read_comment(row: &Row) -> rusqlite::Result<Comment> {
    let side: String = row.get(2)?;
    let line: i64 = row.get(3)?;
    Ok(Comment {
        id: row.get(0)?,
        place: CommentPlace {
            path: row.get(1)?,
            side: if side == side_name(Side::Old) {
                Side::Old
            } else {
                Side::New
            },
            line: line as usize,
            code: row.get(4)?,
        },
        text: row.get(5)?,
        written_at: as_time(row.get(6)?),
        sent_at: row.get::<_, Option<i64>>(7)?.map(as_time),
        handled_at: row.get::<_, Option<i64>>(8)?.map(as_time),
        answer: row.get(9)?,
        commit: row.get(10)?,
        is_closed: row.get(11)?,
        branch: row.get(12)?,
    })
}

pub(crate) fn side_name(side: Side) -> &'static str {
    match side {
        Side::Old => "old",
        Side::New => "new",
    }
}

fn as_time(seconds: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds.unsigned_abs())
}

fn seconds_now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}
