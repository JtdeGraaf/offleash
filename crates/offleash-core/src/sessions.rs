//! Which AI session a review belongs to, so its comments wake that one and no other.

use std::collections::HashMap;
use std::env;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior, params};

use crate::comments::WorktreeKey;
use crate::database::{DatabaseError, check_version, open_database, read_version};

/// Claude Code sets it for the programs it starts.
const SESSION_VARIABLE: &str = "CLAUDE_CODE_SESSION_ID";

/// The session that started this program. Null when the user did, or an AI tool that doesn't say.
pub fn current_session() -> Option<String> {
    env::var(SESSION_VARIABLE).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedSession {
    pub id: String,
    /// What it calls itself.
    pub name: Option<String>,
}

pub struct Sessions(Connection);

impl Sessions {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    /// The session opened this review, so from now on the comments are for that one. Without a name it keeps the one
    /// it had.
    pub fn link(
        &mut self,
        session: &str,
        name: Option<&str>,
        worktree: &WorktreeKey,
    ) -> Result<(), DatabaseError> {
        check_version(&self.0)?;
        let name = name.map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "));
        let name = name.filter(|name| !name.is_empty());
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO sessions (id, name) VALUES (?1, ?2)
             ON CONFLICT (id) DO UPDATE SET name = coalesce(excluded.name, name)",
            params![session, name],
        )?;
        transaction.execute(
            "INSERT OR REPLACE INTO review_sessions (worktree, session) VALUES (?1, ?2)",
            params![worktree.as_str(), session],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Null when no session opened it, such as when the user did.
    pub fn session_of(
        &self,
        worktree: &WorktreeKey,
    ) -> Result<Option<LinkedSession>, DatabaseError> {
        let session = self
            .0
            .query_row(
                "SELECT id, name FROM review_sessions JOIN sessions ON id = session WHERE worktree = ?1",
                [worktree.as_str()],
                |row| {
                    Ok(LinkedSession {
                        id: row.get(0)?,
                        name: row.get(1)?,
                    })
                },
            )
            .optional()?;
        Ok(session)
    }

    /// The name of the session each review is linked to, for those that have one.
    pub fn names_by_worktree(&self) -> Result<HashMap<WorktreeKey, String>, DatabaseError> {
        let names = self
            .0
            .prepare(
                "SELECT worktree, name FROM review_sessions JOIN sessions ON id = session
                 WHERE name IS NOT NULL",
            )?
            .query_map([], |row| {
                Ok((WorktreeKey::from_saved(row.get(0)?), row.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(names)
    }

    /// A number that changes when another program saved something.
    pub fn version(&self) -> Result<i64, DatabaseError> {
        read_version(&self.0)
    }

    pub fn worktrees_of(&self, session: &str) -> Result<Vec<WorktreeKey>, DatabaseError> {
        let worktrees = self
            .0
            .prepare("SELECT worktree FROM review_sessions WHERE session = ?1 ORDER BY worktree")?
            .query_map([session], |row| Ok(WorktreeKey::from_saved(row.get(0)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(worktrees)
    }

    /// Takes over from an earlier waiter of the same session. Returns the number of the new one.
    pub(crate) fn start_waiting(&self, session: &str) -> Result<i64, DatabaseError> {
        check_version(&self.0)?;
        let waiter = self.0.query_row(
            "UPDATE sessions SET waiter = waiter + 1 WHERE id = ?1 RETURNING waiter",
            [session],
            |row| row.get(0),
        )?;
        Ok(waiter)
    }

    pub(crate) fn is_latest_waiter(
        &self,
        session: &str,
        waiter: i64,
    ) -> Result<bool, DatabaseError> {
        let latest: i64 = self.0.query_row(
            "SELECT waiter FROM sessions WHERE id = ?1",
            [session],
            |row| row.get(0),
        )?;
        Ok(latest == waiter)
    }
}
