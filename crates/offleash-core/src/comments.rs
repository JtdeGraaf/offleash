use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{fs, io};

use rusqlite::{Connection, Row, TransactionBehavior, params};
use thiserror::Error;

const FILE_NAME: &str = "offleash.db";
const SCHEMA: &str = include_str!("../database/1-comments.sql");
const SCHEMA_VERSION: i64 = 1;
/// The window, the MCP server and the hook can all write at the same moment.
const LONGEST_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Error)]
pub enum CommentError {
    #[error("the folder for comments could not be made: {0}")]
    Folder(#[source] io::Error),
    #[error("the comments could not be read or saved: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("the comments were saved by a newer version of Offleash")]
    TooNew,
    #[error("there is no open comment {0} in this worktree")]
    NotFound(i64),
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
    /// The commit that was checked out when it was written.
    pub commit: String,
    pub place: CommentPlace,
    pub text: String,
    /// An agent has seen it.
    pub is_sent: bool,
    /// What an agent says it did about it. Null while the comment is open.
    pub answer: Option<String>,
}

/// A worktree as comments know it: the same for every way to write its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeKey(String);

impl WorktreeKey {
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
    pub fn open(data_folder: &Path) -> Result<Self, CommentError> {
        fs::create_dir_all(data_folder).map_err(CommentError::Folder)?;
        let path: PathBuf = data_folder.join(FILE_NAME);
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(LONGEST_WAIT)?;
        connection.pragma_update(None, "journal_mode", "wal")?;

        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 =
            transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(CommentError::TooNew);
        }
        if version < SCHEMA_VERSION {
            transaction.execute_batch(SCHEMA)?;
            transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        transaction.commit()?;
        Ok(Self(connection))
    }

    /// `commit` is the one that was checked out.
    pub fn add(
        &self,
        worktree: &WorktreeKey,
        commit: &str,
        place: &CommentPlace,
        text: &str,
    ) -> Result<(), CommentError> {
        self.0.execute(
            "INSERT INTO comments (worktree, commit_id, path, side, line, code, text, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                worktree.0,
                commit,
                place.path,
                side_name(place.side),
                place.line as i64,
                place.code,
                text,
                seconds_now()
            ],
        )?;
        Ok(())
    }

    /// Everything the user has not closed, oldest first.
    pub fn read(&self, worktree: &WorktreeKey) -> Result<Vec<Comment>, CommentError> {
        self.select(worktree, "closed_at IS NULL")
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
        let count = self.0.execute(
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
        self.0.execute(
            "UPDATE comments SET handled_at = NULL, sent_at = NULL, answer = NULL WHERE id = ?1",
            [id],
        )?;
        Ok(())
    }

    /// The user is finished with it. It stays in the database.
    pub fn close(&self, id: i64) -> Result<(), CommentError> {
        self.0.execute(
            "UPDATE comments SET closed_at = ?2 WHERE id = ?1",
            params![id, seconds_now()],
        )?;
        Ok(())
    }

    pub fn move_to_line(&self, id: i64, line: usize) -> Result<(), CommentError> {
        self.0.execute(
            "UPDATE comments SET line = ?2 WHERE id = ?1",
            params![id, line as i64],
        )?;
        Ok(())
    }

    /// A number that changes when the MCP server or the hook saved something.
    pub fn version(&self) -> Result<i64, CommentError> {
        Ok(self
            .0
            .pragma_query_value(None, "data_version", |row| row.get(0))?)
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
            "SELECT id, path, side, line, code, text, sent_at IS NOT NULL, answer, commit_id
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
        is_sent: row.get(6)?,
        answer: row.get(7)?,
        commit: row.get(8)?,
    })
}

pub(crate) fn side_name(side: Side) -> &'static str {
    match side {
        Side::Old => "old",
        Side::New => "new",
    }
}

fn seconds_now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}
