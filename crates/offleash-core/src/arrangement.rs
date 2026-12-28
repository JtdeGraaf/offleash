//! Groups an AI tool put the changes in, in place of the ones Offleash works out itself.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::{TransactionBehavior, params};
use thiserror::Error;

use crate::changes::FileChange;
use crate::comments::WorktreeKey;
use crate::database::{Database, DatabaseError, open_database, read_version};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrangedGroup {
    pub title: String,
    /// What the reader should know about it.
    pub note: Option<String>,
    /// In the order to read them.
    pub paths: Vec<String>,
}

/// Why groups can't be used. Nothing is saved then.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ArrangementMistake {
    #[error("group {0} has no title")]
    NoTitle(usize),
    #[error("the group \"{0}\" has no files")]
    NoFiles(String),
    #[error("these files are in more than one place: {}", .0.join(", "))]
    Repeated(Vec<String>),
    #[error("these files are not among the changes: {}", .0.join(", "))]
    NotChanged(Vec<String>),
}

/// Changed files the AI tool has said nothing about. Nobody has to explain generated ones.
pub fn count_without_group(changes: &[FileChange], groups: &[ArrangedGroup]) -> usize {
    let grouped: HashSet<&String> = groups.iter().flat_map(|group| &group.paths).collect();
    let is_left = |change: &&FileChange| !change.is_generated && !grouped.contains(&change.path);
    changes.iter().filter(is_left).count()
}

pub fn check_arrangement(
    groups: &[ArrangedGroup],
    changes: &[FileChange],
) -> Result<(), ArrangementMistake> {
    for (position, group) in groups.iter().enumerate() {
        if group.title.is_empty() {
            return Err(ArrangementMistake::NoTitle(position + 1));
        }
        if group.paths.is_empty() {
            return Err(ArrangementMistake::NoFiles(group.title.clone()));
        }
    }
    let changed: HashSet<&str> = changes.iter().map(|change| change.path.as_str()).collect();
    let paths = || groups.iter().flat_map(|group| &group.paths);
    let unknown: Vec<String> = paths()
        .filter(|path| !changed.contains(path.as_str()))
        .cloned()
        .collect();
    if !unknown.is_empty() {
        return Err(ArrangementMistake::NotChanged(unknown));
    }
    let mut known = HashSet::new();
    let repeated: Vec<String> = paths()
        .filter(|path| !known.insert(*path))
        .cloned()
        .collect();
    if !repeated.is_empty() {
        return Err(ArrangementMistake::Repeated(repeated));
    }
    Ok(())
}

/// The arranged groups of all worktrees, in the app's own data folder.
pub struct Arrangements(Database);

impl Arrangements {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    /// Empty when Offleash's own groups are used. `branch` is null when a commit is checked out.
    pub fn read(
        &self,
        worktree: &WorktreeKey,
        branch: Option<&str>,
    ) -> Result<Vec<ArrangedGroup>, DatabaseError> {
        let mut statement = self.0.prepare(
            "SELECT arranged_groups.position, title, note, path
             FROM arranged_groups JOIN arranged_files
               ON arranged_files.worktree = arranged_groups.worktree
              AND arranged_files.branch IS arranged_groups.branch
              AND arranged_files.group_position = arranged_groups.position
             WHERE arranged_groups.worktree = ?1 AND arranged_groups.branch IS ?2
             ORDER BY arranged_groups.position, arranged_files.position",
        )?;
        let mut rows = statement.query(params![worktree.as_str(), branch])?;
        let mut groups: Vec<ArrangedGroup> = Vec::new();
        let mut last_position = None;
        while let Some(row) = rows.next()? {
            let position: i64 = row.get(0)?;
            let path = row.get(3)?;
            match groups.last_mut() {
                Some(group) if last_position == Some(position) => group.paths.push(path),
                _ => groups.push(ArrangedGroup {
                    title: row.get(1)?,
                    note: row.get(2)?,
                    paths: vec![path],
                }),
            }
            last_position = Some(position);
        }
        Ok(groups)
    }

    /// Takes the place of what was arranged before. Without groups, Offleash uses its own again.
    pub fn save(
        &mut self,
        worktree: &WorktreeKey,
        branch: Option<&str>,
        groups: &[ArrangedGroup],
    ) -> Result<(), DatabaseError> {
        let worktree = worktree.as_str();
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for table in ["arranged_groups", "arranged_files"] {
            transaction.execute(
                &format!("DELETE FROM {table} WHERE worktree = ?1 AND branch IS ?2"),
                params![worktree, branch],
            )?;
        }
        for (number, group) in groups.iter().enumerate() {
            transaction.execute(
                "INSERT INTO arranged_groups (worktree, branch, position, title, note)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![worktree, branch, number as i64, group.title, group.note],
            )?;
            for (position, path) in group.paths.iter().enumerate() {
                transaction.execute(
                    "INSERT INTO arranged_files (worktree, branch, path, group_position, position)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![worktree, branch, path, number as i64, position as i64],
                )?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// A number that changes when another program saved something.
    pub fn version(&self) -> Result<i64, DatabaseError> {
        read_version(&self.0)
    }
}
