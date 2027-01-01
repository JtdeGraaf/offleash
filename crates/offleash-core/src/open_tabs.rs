//! Which reviews were open, so they open again after a restart.

use std::path::{Path, PathBuf};

use rusqlite::{TransactionBehavior, params};

use crate::comments::WorktreeKey;
use crate::database::{Database, DatabaseError, open_database};
use crate::git::GitError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedTab {
    /// The worktree it was opened from.
    pub folder: PathBuf,
    /// Null when a commit was checked out.
    pub branch: Option<String>,
    /// False for a branch that is looked at as it is in git.
    pub is_checked_out: bool,
    pub base: String,
    /// Null for a review on its own.
    pub together: Option<SavedTogether>,
}

/// What a review is together with the others that have the same number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedTogether {
    pub number: i64,
    pub title: String,
}

impl SavedTab {
    /// Whether it can never open again. Anything else can be better the next time, such as a git that gave no answer.
    pub fn is_gone(&self, reason: &GitError) -> bool {
        matches!(reason, GitError::NotFound(_) | GitError::NotAWorktree(_))
            || !self.folder.join(".git").exists()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedTabs {
    pub tabs: Vec<SavedTab>,
    /// Null for the inbox.
    pub shown: Option<usize>,
}

impl SavedTabs {
    /// What the worktree is compared with on screen. Null when no tab shows the branch that is checked out there.
    pub fn find_base(&self, worktree: &WorktreeKey, branch: Option<&str>) -> Option<String> {
        let is_same = |tab: &&SavedTab| {
            tab.is_checked_out
                && tab.branch.as_deref() == branch
                && WorktreeKey::find(&tab.folder).as_ref() == Some(worktree)
        };
        // The same worktree can be open twice, with two bases.
        let shown = self.shown.and_then(|shown| self.tabs.get(shown));
        let mut tabs = shown.into_iter().chain(&self.tabs);
        tabs.find(is_same).map(|tab| tab.base.clone())
    }
}

pub struct OpenTabs(Database);

impl OpenTabs {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    pub fn read(&self) -> Result<SavedTabs, DatabaseError> {
        let mut statement = self.0.prepare(
            "SELECT worktree, branch, is_checked_out, base, is_shown, together, together_title
             FROM open_tabs ORDER BY position",
        )?;
        let mut rows = statement.query([])?;
        let mut saved = SavedTabs::default();
        while let Some(row) = rows.next()? {
            if row.get(4)? {
                saved.shown = Some(saved.tabs.len());
            }
            let together = match (row.get(5)?, row.get(6)?) {
                (Some(number), Some(title)) => Some(SavedTogether { number, title }),
                _ => None,
            };
            saved.tabs.push(SavedTab {
                folder: PathBuf::from(row.get::<_, String>(0)?),
                branch: row.get(1)?,
                is_checked_out: row.get(2)?,
                base: row.get(3)?,
                together,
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
                "INSERT INTO open_tabs
                 (position, worktree, branch, is_checked_out, base, is_shown, together, together_title)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    position as i64,
                    tab.folder.to_string_lossy(),
                    tab.branch,
                    tab.is_checked_out,
                    tab.base,
                    open.shown == Some(position),
                    tab.together.as_ref().map(|together| together.number),
                    tab.together.as_ref().map(|together| &together.title),
                ],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }
}
