use std::path::Path;

use rusqlite::OptionalExtension as _;

use crate::comments::WorktreeKey;
use crate::database::{Database, DatabaseError, open_database};

/// Which worktrees Offleash made for a pull request, in the app's own data folder.
pub struct OpenedPullRequests(Database);

impl OpenedPullRequests {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    pub fn save(&self, worktree: &WorktreeKey, link: &str) -> Result<(), DatabaseError> {
        self.0.execute(
            "INSERT OR REPLACE INTO opened_pull_requests (worktree, link) VALUES (?1, ?2)",
            [worktree.as_str(), link],
        )?;
        Ok(())
    }

    /// The link. Null for a worktree that Offleash didn't make.
    pub fn link_of(&self, worktree: &WorktreeKey) -> Result<Option<String>, DatabaseError> {
        let link = self
            .0
            .query_row(
                "SELECT link FROM opened_pull_requests WHERE worktree = ?1",
                [worktree.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(link)
    }
}
