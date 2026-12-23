//! Which reviews were open, so they open again after a restart.

use std::path::{Path, PathBuf};

use rusqlite::{TransactionBehavior, params};

use crate::database::{Database, DatabaseError, open_database};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedTab {
    /// The worktree it was opened from.
    pub folder: PathBuf,
    /// Null when a commit was checked out.
    pub branch: Option<String>,
    /// False for a branch that is looked at as it is in git.
    pub is_checked_out: bool,
    pub base: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedTabs {
    pub tabs: Vec<SavedTab>,
    /// Null for the inbox.
    pub shown: Option<usize>,
}

pub struct OpenTabs(Database);

impl OpenTabs {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    pub fn read(&self) -> Result<SavedTabs, DatabaseError> {
        let mut statement = self.0.prepare(
            "SELECT worktree, branch, is_checked_out, base, is_shown
             FROM open_tabs ORDER BY position",
        )?;
        let mut rows = statement.query([])?;
        let mut saved = SavedTabs::default();
        while let Some(row) = rows.next()? {
            if row.get(4)? {
                saved.shown = Some(saved.tabs.len());
            }
            saved.tabs.push(SavedTab {
                folder: PathBuf::from(row.get::<_, String>(0)?),
                branch: row.get(1)?,
                is_checked_out: row.get(2)?,
                base: row.get(3)?,
            });
        }
        Ok(saved)
    }

    /// Takes the place of what was saved before.
    pub fn save(&mut self, open: &SavedTabs) -> Result<(), DatabaseError> {
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute("DELETE FROM open_tabs", [])?;
        for (position, tab) in open.tabs.iter().enumerate() {
            transaction.execute(
                "INSERT INTO open_tabs (position, worktree, branch, is_checked_out, base, is_shown)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    position as i64,
                    tab.folder.to_string_lossy(),
                    tab.branch,
                    tab.is_checked_out,
                    tab.base,
                    open.shown == Some(position),
                ],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }
}
