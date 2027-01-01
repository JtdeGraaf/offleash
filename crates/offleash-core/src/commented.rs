//! What the changes looked like when the user sent a comment, to show only what an agent did after that.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::params;

use crate::changes::FileChange;
use crate::comments::WorktreeKey;
use crate::database::{Database, DatabaseError, check_version, open_database};
use crate::patch::{Between, patch_between};
use crate::reviewed::start_of_comparison;

/// The patch of each change then, by path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentedChanges(HashMap<String, String>);

impl CommentedChanges {
    pub fn new(changes: &[FileChange]) -> Self {
        let patches = changes.iter();
        Self(
            patches
                .map(|change| (change.path.clone(), change.patch.clone()))
                .collect(),
        )
    }

    pub fn has(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }

    /// Remembers this file as it was in `earlier`, because the user did not see what is new in it.
    pub fn keep(&mut self, earlier: &Self, path: &str) {
        match earlier.0.get(path) {
            Some(patch) => self.0.insert(path.to_owned(), patch.clone()),
            None => self.0.remove(path),
        };
    }

    /// The same file with only what is new. The whole change when that can't be told apart, and null when nothing is
    /// new.
    pub fn since(&self, change: &FileChange, lines_around_change: usize) -> Option<FileChange> {
        let Some(before) = self.0.get(&change.path) else {
            return Some(change.clone());
        };
        if *before == change.patch {
            return None;
        }
        match patch_between(&change.path, before, &change.patch, lines_around_change) {
            Between::Same => None,
            Between::NotKnown => Some(change.clone()),
            Between::Patch(patch) => Some(FileChange {
                patch,
                ..change.clone()
            }),
        }
    }
}

/// Where they are kept for one branch and base.
pub struct CommentedStore {
    database: Database,
    worktree: WorktreeKey,
    comparison: String,
}

impl CommentedStore {
    /// `branch` is null when a commit is checked out.
    pub fn open(
        data_folder: &Path,
        worktree: WorktreeKey,
        branch: Option<&str>,
        base: &str,
    ) -> Result<Self, DatabaseError> {
        Ok(Self {
            database: open_database(data_folder)?,
            worktree,
            comparison: format!("{}{base}", start_of_comparison(branch)),
        })
    }

    /// Null when no comment was sent yet.
    pub fn read(&self) -> Result<Option<CommentedChanges>, DatabaseError> {
        let changes: HashMap<String, String> = self
            .database
            .prepare(
                "SELECT path, patch FROM commented_changes WHERE worktree = ?1 AND comparison = ?2",
            )?
            .query_map([self.worktree.as_str(), &self.comparison], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok((!changes.is_empty()).then_some(CommentedChanges(changes)))
    }

    /// In place of what was there. All of them, or none when it fails.
    pub fn save(&mut self, changes: &CommentedChanges) -> Result<(), DatabaseError> {
        check_version(&self.database)?;
        let transaction = self.database.transaction()?;
        transaction.execute(
            "DELETE FROM commented_changes WHERE worktree = ?1 AND comparison = ?2",
            [self.worktree.as_str(), &self.comparison],
        )?;
        for (path, patch) in &changes.0 {
            transaction.execute(
                "INSERT INTO commented_changes (worktree, comparison, path, patch)
                 VALUES (?1, ?2, ?3, ?4)",
                params![self.worktree.as_str(), self.comparison, path, patch],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }
}
