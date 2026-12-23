use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, params};

use crate::changes::FileChange;
use crate::comments::WorktreeKey;
use crate::database::{DatabaseError, open_database};
use crate::patch::patch_between;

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
    comparison: String,
    /// What each change looked like when it was reviewed, by path.
    changes: HashMap<String, ReviewedChange>,
}

struct ReviewedChange {
    fingerprint: String,
    /// Null when it was reviewed with a version of Offleash that didn't keep it.
    patch: Option<String>,
}

impl ReviewedFiles {
    /// `comparison` says which branches are compared. Empty for the worktree itself with the main branch.
    pub fn open(
        data_folder: &Path,
        worktree: WorktreeKey,
        comparison: String,
    ) -> Result<Self, DatabaseError> {
        let connection = open_database(data_folder)?;
        let changes = connection
            .prepare(
                "SELECT path, fingerprint, patch FROM reviewed_files
                 WHERE worktree = ?1 AND comparison = ?2",
            )?
            .query_map([worktree.as_str(), &comparison], |row| {
                let change = ReviewedChange {
                    fingerprint: row.get(1)?,
                    patch: row.get(2)?,
                };
                Ok((row.get(0)?, change))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            connection,
            worktree,
            comparison,
            changes,
        })
    }

    pub fn state_of(&self, change: &FileChange) -> ReviewState {
        match self.changes.get(&change.path) {
            None => ReviewState::ToReview,
            Some(reviewed) if reviewed.fingerprint == change.fingerprint() => ReviewState::Reviewed,
            Some(_) => ReviewState::ChangedSince,
        }
    }

    /// The same file with only what is new since it was reviewed. Null when that isn't known.
    pub fn since_review(
        &self,
        change: &FileChange,
        lines_around_change: usize,
    ) -> Option<FileChange> {
        if self.state_of(change) != ReviewState::ChangedSince {
            return None;
        }
        let reviewed = self.changes.get(&change.path)?.patch.as_ref()?;
        let patch = patch_between(&change.path, reviewed, &change.patch, lines_around_change)?;
        Some(FileChange {
            patch,
            ..change.clone()
        })
    }

    /// All of them, or none when it fails.
    pub fn mark(&mut self, changes: &[&FileChange]) -> Result<(), DatabaseError> {
        let marked: Vec<(String, ReviewedChange)> = changes
            .iter()
            .map(|change| {
                let reviewed = ReviewedChange {
                    fingerprint: change.fingerprint(),
                    patch: Some(change.patch.clone()),
                };
                (change.path.clone(), reviewed)
            })
            .collect();
        let transaction = self.connection.transaction()?;
        for (path, reviewed) in &marked {
            transaction.execute(
                "INSERT OR REPLACE INTO reviewed_files (worktree, comparison, path, fingerprint, patch)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    self.worktree.as_str(),
                    self.comparison,
                    path,
                    reviewed.fingerprint,
                    reviewed.patch
                ],
            )?;
        }
        transaction.commit()?;
        self.changes.extend(marked);
        Ok(())
    }

    /// All of them, or none when it fails.
    pub fn unmark(&mut self, changes: &[&FileChange]) -> Result<(), DatabaseError> {
        let transaction = self.connection.transaction()?;
        for change in changes {
            transaction.execute(
                "DELETE FROM reviewed_files WHERE worktree = ?1 AND comparison = ?2 AND path = ?3",
                params![self.worktree.as_str(), self.comparison, change.path],
            )?;
        }
        transaction.commit()?;
        for change in changes {
            self.changes.remove(&change.path);
        }
        Ok(())
    }
}
