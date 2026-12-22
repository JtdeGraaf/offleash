use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, params};

use crate::changes::FileChange;
use crate::comments::WorktreeKey;
use crate::database::{DatabaseError, open_database};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewState {
    ToReview,
    Reviewed,
    /// It was reviewed, but the change is different now.
    ChangedSince,
}

/// Which files of a worktree the user has reviewed.
pub struct ReviewedFiles {
    connection: Connection,
    worktree: WorktreeKey,
    /// What each change looked like when it was reviewed, by path.
    fingerprints: HashMap<String, String>,
}

impl ReviewedFiles {
    pub fn open(data_folder: &Path, worktree: WorktreeKey) -> Result<Self, DatabaseError> {
        let connection = open_database(data_folder)?;
        let fingerprints = connection
            .prepare("SELECT path, fingerprint FROM reviewed_files WHERE worktree = ?1")?
            .query_map([worktree.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            connection,
            worktree,
            fingerprints,
        })
    }

    pub fn state_of(&self, change: &FileChange) -> ReviewState {
        match self.fingerprints.get(&change.path) {
            None => ReviewState::ToReview,
            Some(reviewed) if *reviewed == change.fingerprint() => ReviewState::Reviewed,
            Some(_) => ReviewState::ChangedSince,
        }
    }

    /// All of them, or none when it fails.
    pub fn mark(&mut self, changes: &[&FileChange]) -> Result<(), DatabaseError> {
        let marked: Vec<(String, String)> = changes
            .iter()
            .map(|change| (change.path.clone(), change.fingerprint()))
            .collect();
        let transaction = self.connection.transaction()?;
        for (path, fingerprint) in &marked {
            transaction.execute(
                "INSERT OR REPLACE INTO reviewed_files (worktree, path, fingerprint)
                 VALUES (?1, ?2, ?3)",
                params![self.worktree.as_str(), path, fingerprint],
            )?;
        }
        transaction.commit()?;
        self.fingerprints.extend(marked);
        Ok(())
    }

    /// All of them, or none when it fails.
    pub fn unmark(&mut self, changes: &[&FileChange]) -> Result<(), DatabaseError> {
        let transaction = self.connection.transaction()?;
        for change in changes {
            transaction.execute(
                "DELETE FROM reviewed_files WHERE worktree = ?1 AND path = ?2",
                params![self.worktree.as_str(), change.path],
            )?;
        }
        transaction.commit()?;
        for change in changes {
            self.fingerprints.remove(&change.path);
        }
        Ok(())
    }
}
