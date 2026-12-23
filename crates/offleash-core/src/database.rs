use std::path::Path;
use std::time::Duration;
use std::{fs, io};

use rusqlite::{Connection, TransactionBehavior};
use thiserror::Error;

const FILE_NAME: &str = "offleash.db";
/// Each one brings the database to the next version. Never change one, only add.
const STEPS: [&str; 6] = [
    include_str!("../database/1-comments.sql"),
    include_str!("../database/2-window-requests.sql"),
    include_str!("../database/3-reviewed-files.sql"),
    include_str!("../database/4-reviewed-patches.sql"),
    include_str!("../database/5-arranged-groups.sql"),
    include_str!("../database/6-comparisons.sql"),
];
/// The window and several AI tools can all write at the same moment.
const LONGEST_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Error)]
pub enum DatabaseError {
    #[error("the data folder could not be made: {0}")]
    Folder(#[source] io::Error),
    #[error("the database could not be read or written: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("the data was saved by a newer version of Offleash")]
    TooNew,
}

/// Opens the database in the app's own data folder, and makes it when it isn't there.
pub(crate) fn open_database(data_folder: &Path) -> Result<Connection, DatabaseError> {
    fs::create_dir_all(data_folder).map_err(DatabaseError::Folder)?;
    let mut connection = Connection::open(data_folder.join(FILE_NAME))?;
    connection.busy_timeout(LONGEST_WAIT)?;
    connection.pragma_update(None, "journal_mode", "wal")?;

    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: u32 = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let missing_steps = STEPS.get(version as usize..).ok_or(DatabaseError::TooNew)?;
    for step in missing_steps {
        transaction.execute_batch(step)?;
    }
    if !missing_steps.is_empty() {
        transaction.pragma_update(None, "user_version", STEPS.len() as u32)?;
    }
    transaction.commit()?;
    Ok(connection)
}

/// A number that changes when another connection saved something.
pub(crate) fn read_version(connection: &Connection) -> Result<i64, DatabaseError> {
    Ok(connection.pragma_query_value(None, "data_version", |row| row.get(0))?)
}
