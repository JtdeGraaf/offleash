//! What an AI tool wrote about a change, for the user to read first.

use std::path::Path;
use std::time::{Duration, SystemTime};

use rusqlite::{OptionalExtension as _, TransactionBehavior, params};
use thiserror::Error;

use crate::changes::FileChange;
use crate::comments::{WorktreeKey, as_time, seconds_now};
use crate::database::{Database, DatabaseError, check_version, open_database};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub text: String,
    pub written_at: SystemTime,
}

impl Summary {
    /// The files it can't know about, because they changed after it was written.
    pub fn count_newer(&self, changes: &[FileChange]) -> usize {
        // It is saved in whole seconds, and the last edit is often in the same one.
        let written_at = self.written_at + Duration::from_secs(1);
        let times = changes.iter().filter_map(|change| change.changed_at);
        times.filter(|time| *time > written_at).count()
    }
}

/// Nothing is saved then.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("this summary has {length} characters. Keep it under {most}, so it is quick to read")]
pub struct TooLong {
    pub length: usize,
    pub most: usize,
}

pub fn check_summary(text: &str, most: usize) -> Result<(), TooLong> {
    let length = text.chars().count();
    if length > most {
        return Err(TooLong { length, most });
    }
    Ok(())
}

/// The summaries of all worktrees, in the app's own data folder.
pub struct Summaries(Database);

impl Summaries {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    /// Null when nobody wrote one. `branch` is null when a commit is checked out.
    pub fn read(
        &self,
        worktree: &WorktreeKey,
        branch: Option<&str>,
    ) -> Result<Option<Summary>, DatabaseError> {
        let summary = self.0.query_row(
            "SELECT text, written_at FROM summaries WHERE worktree = ?1 AND branch IS ?2",
            params![worktree.as_str(), branch],
            |row| {
                Ok(Summary {
                    text: row.get(0)?,
                    written_at: as_time(row.get(1)?),
                })
            },
        );
        Ok(summary.optional()?)
    }

    /// Takes the place of the one before. An empty text only removes that one.
    pub fn save(
        &mut self,
        worktree: &WorktreeKey,
        branch: Option<&str>,
        text: &str,
    ) -> Result<(), DatabaseError> {
        check_version(&self.0)?;
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "DELETE FROM summaries WHERE worktree = ?1 AND branch IS ?2",
            params![worktree.as_str(), branch],
        )?;
        if !text.is_empty() {
            transaction.execute(
                "INSERT INTO summaries (worktree, branch, text, written_at) VALUES (?1, ?2, ?3, ?4)",
                params![worktree.as_str(), branch, text, seconds_now()],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }
}
