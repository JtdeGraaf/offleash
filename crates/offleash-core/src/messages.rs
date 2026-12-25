//! What Offleash told the user about itself, to read again later.

use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use rusqlite::{TransactionBehavior, params};

use crate::comments::{as_time, seconds_now};
use crate::database::{DatabaseError, open_database};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub told_at: SystemTime,
}

pub struct Messages {
    data_folder: Arc<Path>,
}

impl Messages {
    pub fn new(data_folder: Arc<Path>) -> Self {
        Self { data_folder }
    }

    /// Gives back all of them, the newest first. The same text is kept once, at the last time it was told.
    /// Older ones than `most` are forgotten.
    pub fn add(&self, text: &str, most: usize) -> Result<Vec<Message>, DatabaseError> {
        let mut database = open_database(&self.data_folder)?;
        let saving = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
        saving.execute(
            "INSERT OR REPLACE INTO messages (text, told_at) VALUES (?1, ?2)",
            params![text, seconds_now()],
        )?;
        saving.execute(
            "DELETE FROM messages WHERE rowid NOT IN
             (SELECT rowid FROM messages ORDER BY told_at DESC, rowid DESC LIMIT ?1)",
            [most as i64],
        )?;
        saving.commit()?;
        self.read()
    }

    pub fn read(&self) -> Result<Vec<Message>, DatabaseError> {
        let database = open_database(&self.data_folder)?;
        let mut newest_first = database
            .prepare("SELECT text, told_at FROM messages ORDER BY told_at DESC, rowid DESC")?;
        let messages = newest_first.query_map([], |row| {
            Ok(Message {
                text: row.get(0)?,
                told_at: as_time(row.get(1)?),
            })
        })?;
        Ok(messages.collect::<Result<_, _>>()?)
    }
}
