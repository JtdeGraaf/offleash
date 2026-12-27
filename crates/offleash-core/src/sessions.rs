//! Which AI session a review belongs to, so its comments wake that one and no other.

use std::collections::HashMap;
use std::env;
use std::path::Path;
use std::process;

use rusqlite::{TransactionBehavior, params};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::comments::{WorktreeKey, seconds_now};
use crate::database::{Database, DatabaseError, check_version, open_database, read_version};

/// Claude Code sets it for the programs it starts.
const SESSION_VARIABLE: &str = "CLAUDE_CODE_SESSION_ID";

/// The same for the program the session itself runs in.
const PROCESS_VARIABLE: &str = "CLAUDE_PID";

/// The program of the session that started this one. Null when it doesn't say.
pub fn session_process() -> Option<u32> {
    env::var(PROCESS_VARIABLE).ok()?.parse().ok()
}

/// The session that started this program. Null when the user did, or an AI tool that doesn't say.
pub fn current_session() -> Option<String> {
    env::var(SESSION_VARIABLE).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedSession {
    pub id: String,
    /// What it calls itself.
    pub name: Option<String>,
    /// Null when no hook told about it.
    pub status: Option<SessionStatus>,
}

impl LinkedSession {
    /// What opens it, for the link in the settings.
    pub fn link(&self, session_link: &str) -> String {
        session_link.replace("{session}", &self.id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    Working,
    /// It stopped, and a comment wakes it.
    Waiting,
    /// It stopped, and only the user can make it go on.
    Stopped,
    Closed,
}

/// What a hook tells about a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Activity {
    Working,
    Stopped,
    Closed,
}

impl Activity {
    fn saved(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Stopped => "stopped",
            Self::Closed => "closed",
        }
    }
}

struct SavedSession {
    id: String,
    name: Option<String>,
    status: Option<String>,
    status_at: Option<i64>,
    process: Option<u32>,
    /// The program that waits to wake it, and since when.
    waiter: Option<(u32, i64)>,
}

impl SavedSession {
    fn look_up(self, running: &RunningPrograms) -> LinkedSession {
        let is_gone = self
            .process
            .zip(self.status_at)
            .is_some_and(|(process, since)| !running.has(process, since));
        let is_waiting = self
            .waiter
            .is_some_and(|(process, since)| running.has(process, since));
        let status = self.status.as_deref().map(|status| match status {
            "closed" => SessionStatus::Closed,
            _ if is_gone => SessionStatus::Closed,
            "working" => SessionStatus::Working,
            _ if is_waiting => SessionStatus::Waiting,
            _ => SessionStatus::Stopped,
        });
        LinkedSession {
            id: self.id,
            name: self.name,
            status,
        }
    }
}

/// Null when the system doesn't tell. Then every program counts as running.
struct RunningPrograms(Option<System>);

impl RunningPrograms {
    fn among(processes: impl Iterator<Item = u32>) -> Self {
        let processes: Vec<Pid> = processes.map(Pid::from_u32).collect();
        let mut system = System::new().ok();
        if let Some(system) = &mut system
            && !processes.is_empty()
        {
            system.refresh_processes_specifics(
                ProcessesToUpdate::Some(&processes),
                true,
                ProcessRefreshKind::nothing(),
            );
        }
        Self(system)
    }

    /// The system gives the number of a program that ended to a new one.
    fn has(&self, process: u32, since: i64) -> bool {
        let Some(system) = &self.0 else {
            return true;
        };
        let program = system.process(Pid::from_u32(process));
        program.is_some_and(|program| program.start_time() as i64 <= since)
    }
}

pub struct Sessions(Database);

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

    /// From now on the comments are for whoever asks, or works in the worktree.
    pub fn unlink(&self, worktree: &WorktreeKey) -> Result<(), DatabaseError> {
        check_version(&self.0)?;
        self.0.execute(
            "DELETE FROM review_sessions WHERE worktree = ?1",
            [worktree.as_str()],
        )?;
        Ok(())
    }

    /// Null when no session opened it, such as when the user did.
    pub fn session_of(
        &self,
        worktree: &WorktreeKey,
    ) -> Result<Option<LinkedSession>, DatabaseError> {
        Ok(self.by_worktree()?.remove(worktree))
    }

    /// The session each review is linked to.
    pub fn by_worktree(&self) -> Result<HashMap<WorktreeKey, LinkedSession>, DatabaseError> {
        let saved: Vec<(WorktreeKey, SavedSession)> = self
            .0
            .prepare(
                "SELECT worktree, id, name, status, status_at, process, waiting_process,
                        waiting_since
                 FROM review_sessions JOIN sessions ON id = session",
            )?
            .query_map([], |row| {
                let waiting_process: Option<u32> = row.get(6)?;
                let session = SavedSession {
                    id: row.get(1)?,
                    name: row.get(2)?,
                    status: row.get(3)?,
                    status_at: row.get(4)?,
                    process: row.get(5)?,
                    waiter: waiting_process.zip(row.get(7)?),
                };
                Ok((WorktreeKey::from_saved(row.get(0)?), session))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let processes = saved.iter().flat_map(|(_, session)| {
            let waiter = session.waiter.map(|(process, _)| process);
            session.process.into_iter().chain(waiter)
        });
        let running = RunningPrograms::among(processes);
        let linked = saved
            .into_iter()
            .map(|(worktree, session)| (worktree, session.look_up(&running)));
        Ok(linked.collect())
    }

    /// Remembers what a session does, when it opened a review. `process` is the program it runs in.
    pub(crate) fn record(
        &self,
        session: &str,
        activity: Activity,
        process: Option<u32>,
    ) -> Result<(), DatabaseError> {
        check_version(&self.0)?;
        // Another program means that the session was closed and continued, so what waited for it is gone too.
        self.0.execute(
            "UPDATE sessions
             SET status = ?2, status_at = ?3, process = ?4,
                 waiting_process = CASE WHEN process IS NULL OR process IS ?4 THEN waiting_process END
             WHERE id = ?1 AND (status IS NOT ?2 OR process IS NOT ?4)",
            params![session, activity.saved(), seconds_now(), process],
        )?;
        Ok(())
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

    /// This program takes over from an earlier waiter of the same session. Returns the number of the new one.
    pub(crate) fn start_waiting(&self, session: &str) -> Result<i64, DatabaseError> {
        check_version(&self.0)?;
        let waiter = self.0.query_row(
            "UPDATE sessions SET waiter = waiter + 1, waiting_process = ?2, waiting_since = ?3
             WHERE id = ?1 RETURNING waiter",
            params![session, process::id(), seconds_now()],
            |row| row.get(0),
        )?;
        Ok(waiter)
    }

    /// The comments woke it up, so it works on them.
    pub(crate) fn stop_waiting(&self, session: &str) -> Result<(), DatabaseError> {
        self.0.execute(
            "UPDATE sessions SET status = ?2, status_at = ?3, waiting_process = NULL WHERE id = ?1",
            params![session, Activity::Working.saved(), seconds_now()],
        )?;
        Ok(())
    }

    /// False when a later waiter took over, or when the session was closed.
    pub(crate) fn still_needs(&self, session: &str, waiter: i64) -> Result<bool, DatabaseError> {
        let is_needed = self.0.query_row(
            "SELECT waiter = ?2 AND status IS NOT ?3 FROM sessions WHERE id = ?1",
            params![session, waiter, Activity::Closed.saved()],
            |row| row.get(0),
        )?;
        Ok(is_needed)
    }
}
