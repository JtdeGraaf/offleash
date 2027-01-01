//! How other programs ask for the window. Only one window runs at a time for a data folder.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::types::Type;
use rusqlite::{Row, params};
use serde_json::Value;
use thiserror::Error;

use crate::database::{Database, DatabaseError, open_database, read_version};

const LOCK_NAME: &str = "window.lock";

#[derive(Debug, Error)]
pub enum WindowError {
    #[error(transparent)]
    Database(#[from] DatabaseError),
    #[error("could not find out whether Offleash is open: {0}")]
    Lock(#[source] io::Error),
}

impl From<rusqlite::Error> for WindowError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}

/// Held by the program that has the window. The system lets go of it even after a crash.
pub struct WindowLock(#[allow(dead_code)] File);

/// Null when another program has the window already.
pub fn claim_window(data_folder: &Path) -> Result<Option<WindowLock>, WindowError> {
    let open = || {
        fs::create_dir_all(data_folder)?;
        File::create(data_folder.join(LOCK_NAME))
    };
    let file = open().map_err(WindowError::Lock)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(WindowLock(file))),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(WindowError::Lock(error)),
    }
}

/// What to show. Without a worktree, only the window itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowRequest {
    pub worktree: Option<PathBuf>,
    /// What to compare with. Null means the branch it is stacked on, or else the main branch.
    pub base: Option<String>,
    /// A file in the worktree, with slashes, and a line in it.
    pub path: Option<String>,
    pub line: Option<usize>,
    /// Other worktrees to show together with this one, such as those of the same ticket in other repositories.
    pub together: Vec<PathBuf>,
}

/// Where requests wait until the window takes them.
pub struct WindowRequests(Database);

impl WindowRequests {
    pub fn open(data_folder: &Path) -> Result<Self, WindowError> {
        Ok(Self(open_database(data_folder)?))
    }

    pub fn ask(&self, request: &WindowRequest) -> Result<(), WindowError> {
        let worktree = request.worktree.as_deref().map(Path::to_string_lossy);
        let together = request.together.iter().map(|path| path.to_string_lossy());
        let together = Value::from_iter(together).to_string();
        self.0.execute(
            "INSERT INTO window_requests (worktree, base, path, line, together)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                worktree,
                request.base,
                request.path,
                request.line.map(|line| line as i64),
                together
            ],
        )?;
        Ok(())
    }

    /// Everything that was asked for since the last time, the oldest first.
    pub fn take(&self) -> Result<Vec<WindowRequest>, WindowError> {
        let mut requests: Vec<(i64, WindowRequest)> = self
            .0
            .prepare(
                "DELETE FROM window_requests RETURNING worktree, base, path, line, together, id",
            )?
            .query_map([], |row| Ok((row.get(5)?, read_request(row)?)))?
            .collect::<rusqlite::Result<_>>()?;
        // SQLite gives back deleted rows in any order.
        requests.sort_by_key(|(id, _)| *id);
        Ok(requests.into_iter().map(|(_, request)| request).collect())
    }

    /// A number that changes when another program asked for something.
    pub fn version(&self) -> Result<i64, WindowError> {
        Ok(read_version(&self.0)?)
    }
}

fn read_request(row: &Row) -> rusqlite::Result<WindowRequest> {
    let worktree: Option<String> = row.get(0)?;
    let line: Option<i64> = row.get(3)?;
    let together: String = row.get(4)?;
    // Only Offleash writes it.
    let together = serde_json::from_str(&together)
        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(4, Type::Text, error.into()))?;
    Ok(WindowRequest {
        worktree: worktree.map(PathBuf::from),
        base: row.get(1)?,
        path: row.get(2)?,
        line: line.map(|line| line as usize),
        together,
    })
}
