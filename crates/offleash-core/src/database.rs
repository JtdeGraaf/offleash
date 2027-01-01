use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};
use std::{fs, io};

use rusqlite::{Connection, ErrorCode, TransactionBehavior};
use thiserror::Error;

use crate::screen_thread::expect_slow_work_allowed;

const FILE_NAME: &str = "offleash.db";
/// Each one brings the database to the next version. Never change one, only add.
const STEPS: [&str; 28] = [
    include_str!("../database/1-comments.sql"),
    include_str!("../database/2-window-requests.sql"),
    include_str!("../database/3-reviewed-files.sql"),
    include_str!("../database/4-reviewed-patches.sql"),
    include_str!("../database/5-arranged-groups.sql"),
    include_str!("../database/6-comparisons.sql"),
    include_str!("../database/7-replies.sql"),
    include_str!("../database/8-sessions.sql"),
    include_str!("../database/9-session-status.sql"),
    include_str!("../database/10-waiting-process.sql"),
    include_str!("../database/11-request-queue.sql"),
    include_str!("../database/12-pull-request-reviews.sql"),
    include_str!("../database/13-open-tabs.sql"),
    include_str!("../database/14-needs-user.sql"),
    include_str!("../database/15-discussions.sql"),
    include_str!("../database/16-messages.sql"),
    include_str!("../database/17-about.sql"),
    include_str!("../database/18-commented-changes.sql"),
    include_str!("../database/19-answer-places.sql"),
    include_str!("../database/20-summaries.sql"),
    include_str!("../database/21-pages.sql"),
    include_str!("../database/22-groups-of-a-branch.sql"),
    include_str!("../database/23-page-requests.sql"),
    include_str!("../database/24-notes.sql"),
    include_str!("../database/25-together.sql"),
    include_str!("../database/26-pictures-of-pages.sql"),
    include_str!("../database/27-opened-pull-requests.sql"),
    include_str!("../database/28-pull-request-marks.sql"),
];
/// The window and several AI tools can all write at the same moment.
const LONGEST_WAIT: Duration = Duration::from_secs(1);
/// Another program can be making the database or bringing it up to date, which is slow on a busy PC.
const LONGEST_WAIT_TO_OPEN: Duration = Duration::from_secs(20);
const PAUSE_BETWEEN_TRIES: Duration = Duration::from_millis(10);

#[derive(Debug, Error)]
pub enum DatabaseError {
    #[error("the data folder could not be made: {0}")]
    Folder(#[source] io::Error),
    #[error("the database could not be read or written: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "the data was saved by a newer version of Offleash, so this session has to be started again to use it"
    )]
    TooNew,
}

impl DatabaseError {
    /// Whether another program was writing all the time.
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Sqlite(error)
            if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy))
    }
}

/// The only way to the data, so nothing uses it on the thread that draws the window.
pub(crate) struct Database(Connection);

impl Deref for Database {
    type Target = Connection;

    #[track_caller]
    fn deref(&self) -> &Connection {
        expect_slow_work_allowed();
        &self.0
    }
}

impl DerefMut for Database {
    #[track_caller]
    fn deref_mut(&mut self) -> &mut Connection {
        expect_slow_work_allowed();
        &mut self.0
    }
}

/// Opens the database in the app's own data folder, and makes it when it isn't there.
pub(crate) fn open_database(data_folder: &Path) -> Result<Database, DatabaseError> {
    expect_slow_work_allowed();
    fs::create_dir_all(data_folder).map_err(DatabaseError::Folder)?;
    let mut connection = Connection::open(data_folder.join(FILE_NAME))?;
    connection.busy_timeout(LONGEST_WAIT_TO_OPEN)?;
    if !is_newest(&connection)? {
        bring_up_to_date(&mut connection)?;
    }
    connection.busy_timeout(LONGEST_WAIT)?;
    Ok(Database(connection))
}

fn bring_up_to_date(connection: &mut Connection) -> Result<(), DatabaseError> {
    let_others_read_while_writing(connection)?;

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
    Ok(())
}

/// SQLite doesn't wait for this one by itself when another program opens the same new database.
fn let_others_read_while_writing(connection: &Connection) -> Result<(), DatabaseError> {
    let end = Instant::now() + LONGEST_WAIT_TO_OPEN;
    loop {
        let switched = connection
            .pragma_update(None, "journal_mode", "wal")
            .map_err(DatabaseError::from);
        match switched {
            Err(error) if error.is_busy() && Instant::now() < end => sleep(PAUSE_BETWEEN_TRIES),
            switched => return switched,
        }
    }
}

/// A newer Offleash can have changed the database while this one was open.
pub(crate) fn check_version(connection: &Connection) -> Result<(), DatabaseError> {
    if is_newest(connection)? {
        Ok(())
    } else {
        Err(DatabaseError::TooNew)
    }
}

fn is_newest(connection: &Connection) -> Result<bool, DatabaseError> {
    let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    Ok(version as usize == STEPS.len())
}

/// A number that changes when another connection saved something.
pub(crate) fn read_version(connection: &Connection) -> Result<i64, DatabaseError> {
    Ok(connection.pragma_query_value(None, "data_version", |row| row.get(0))?)
}

#[cfg(test)]
mod tests {
    use std::thread;

    use sha2::{Digest as _, Sha256};
    use tempfile::TempDir;

    use super::*;

    /// The start of the SHA-256 of each step. Add one for a new step, and never change one: databases that already took a
    /// step don't take it again.
    const FINGERPRINTS: [&str; STEPS.len()] = [
        "246c9e92c5482f77",
        "532386ffb1cb7fb4",
        "d34ec86dfb5b51db",
        "236f120f90918d3a",
        "bb1f13cf75b59627",
        "6a9464185c80eed0",
        "bb376b2484eeb628",
        "ce974947596d0b0a",
        "b62583151511da29",
        "2d80ea4c33b0eeaa",
        "63c566aec71ef651",
        "b2b829fad8325b4d",
        "87ab544d2ece823d",
        "b83c29a5111709ab",
        "362cb8370469ab86",
        "bfd0d38ad76d1c83",
        "e75224fb8f2360df",
        "b26c5d24b16ae35c",
        "a97a0b791efb0604",
        "06368d293cc8b02a",
        "b3a61a4b42457eef",
        "5b6b7040342a6a70",
        "0f82faac3695abf3",
        "379a4bac92af1db8",
        "0a265ba9d27ec107",
        "4729f82532144406",
        "e435b912448d274b",
        "98c304a5bcc7b40a",
    ];

    /// Something the user would miss, saved by the version that first had room for it.
    struct Saved {
        version: usize,
        insert: &'static str,
        read: &'static str,
        expected: &'static str,
    }

    const SAVED: [Saved; 16] = [
        Saved {
            version: 1,
            insert: "INSERT INTO comments (worktree, commit_id, path, side, line, code, text, created_at)
                     VALUES ('shop', 'abc', 'a.rs', 'new', 3, 'code', 'Why?', 1)",
            read: "SELECT text || line || is_held || lines_above || needs_user || about FROM comments",
            expected: "Why?3000lines",
        },
        Saved {
            version: 3,
            insert: "INSERT INTO reviewed_files (worktree, path, fingerprint) VALUES ('shop', 'a.rs', 'f1')",
            read: "SELECT worktree || comparison || path || fingerprint FROM reviewed_files",
            expected: "shopa.rsf1",
        },
        Saved {
            version: 5,
            insert: "INSERT INTO arranged_groups (worktree, position, title) VALUES ('shop', 0, 'Login');
                     INSERT INTO arranged_files (worktree, path, group_position, position)
                     VALUES ('shop', 'a.rs', 0, 0)",
            read: "SELECT title || path FROM arranged_groups JOIN arranged_files USING (worktree)",
            expected: "Logina.rs",
        },
        Saved {
            version: 7,
            insert: "INSERT INTO exchanges (comment, text, answer) VALUES (1, 'Why?', 'Because')",
            read: "SELECT exchanges.answer FROM exchanges JOIN comments ON comments.id = comment",
            expected: "Because",
        },
        Saved {
            version: 7,
            insert: "INSERT INTO review_progress (worktree, branch, reviewed, files, seen_at)
                     VALUES ('shop', 'login', 2, 5, 1)",
            read: "SELECT branch || reviewed || files FROM review_progress",
            expected: "login25",
        },
        Saved {
            version: 8,
            insert: "INSERT INTO sessions (id, name) VALUES ('s1', 'Fix login');
                     INSERT INTO review_sessions (worktree, session) VALUES ('shop', 's1')",
            read: "SELECT name || worktree FROM sessions JOIN review_sessions ON session = id",
            expected: "Fix loginshop",
        },
        Saved {
            version: 12,
            insert: "INSERT INTO pull_request_reviews (worktree, link) VALUES ('shop', 'https://a/1')",
            read: "SELECT worktree || link FROM pull_request_reviews",
            expected: "shophttps://a/1",
        },
        Saved {
            version: 13,
            insert: "INSERT INTO open_tabs (position, worktree, branch, is_checked_out, base, is_shown)
                     VALUES (0, 'shop', 'login', 1, 'main', 1)",
            read: "SELECT worktree || branch || base FROM open_tabs",
            expected: "shoploginmain",
        },
        Saved {
            version: 15,
            insert: "INSERT INTO discussions (id, worktree, is_resolved) VALUES (1, 'shop', 0);
                     INSERT INTO discussion_messages (discussion, position, author, text, link, written_at)
                     VALUES (1, 0, 'jan', 'Why?', 'https://a/1', 1)",
            read: "SELECT worktree || author || text FROM discussions JOIN discussion_messages ON discussion = id",
            expected: "shopjanWhy?",
        },
        Saved {
            version: 16,
            insert: "INSERT INTO messages (text, told_at) VALUES ('It crashed', 1)",
            read: "SELECT text || told_at FROM messages",
            expected: "It crashed1",
        },
        Saved {
            version: 18,
            insert: "INSERT INTO commented_changes (worktree, comparison, path, patch)
                     VALUES ('shop', 'login since main', 'a.rs', '+1')",
            read: "SELECT path || patch FROM commented_changes",
            expected: "a.rs+1",
        },
        Saved {
            version: 19,
            insert: "INSERT INTO answer_places (comment, answer, position, path, line, code)
                     VALUES (1, 0, 0, 'a.rs', 3, 'code')",
            read: "SELECT path || line || code FROM answer_places",
            expected: "a.rs3code",
        },
        Saved {
            version: 20,
            insert: "INSERT INTO summaries (worktree, branch, text, written_at)
                     VALUES ('w', 'work', 'short', 5)",
            read: "SELECT text || written_at FROM summaries WHERE branch = 'work'",
            expected: "short5",
        },
        Saved {
            version: 24,
            insert: "INSERT INTO notes (id, text, pattern, files, approved_at)
                     VALUES (1, 'Use our helper', 'format', '*.rs', 5);
                     INSERT INTO note_times (note, comment, repository, asked_at)
                     VALUES (1, 1, '/shop', 5)",
            read: "SELECT text || pattern || files || asked_at FROM notes JOIN note_times ON note = id",
            expected: "Use our helperformat*.rs5",
        },
        Saved {
            version: 27,
            insert: "INSERT INTO opened_pull_requests (worktree, link) VALUES ('shop-pr-7', 'https://a/7')",
            read: "SELECT worktree || link FROM opened_pull_requests",
            expected: "shop-pr-7https://a/7",
        },
        Saved {
            version: 28,
            insert: "INSERT INTO pull_request_marks (link, is_ready, reason, head_commit, marked_at)
                     VALUES ('https://a/7', 1, 'Fine', 'abcdef1', 9)",
            read: "SELECT link || is_ready || reason || head_commit || marked_at FROM pull_request_marks",
            expected: "https://a/71Fineabcdef19",
        },
    ];

    #[test]
    fn everything_saved_by_an_older_version_is_still_there() {
        for version in 1..=STEPS.len() {
            let folder = TempDir::new().unwrap();
            save_with_version(folder.path(), version);

            let database = open_database(folder.path()).unwrap();

            assert!(is_newest(&database).unwrap(), "from version {version}");
            for saved in SAVED.iter().filter(|saved| saved.version <= version) {
                let found: String = database
                    .query_row(saved.read, [], |row| row.get(0))
                    .unwrap();
                assert_eq!(found, saved.expected, "from version {version}");
            }
        }
    }

    #[test]
    fn an_older_database_gets_the_same_tables_as_a_new_one() {
        let new_folder = TempDir::new().unwrap();
        let new_tables = read_tables(&open_database(new_folder.path()).unwrap());
        for version in 1..STEPS.len() {
            let folder = TempDir::new().unwrap();
            save_with_version(folder.path(), version);

            let database = open_database(folder.path()).unwrap();

            assert_eq!(read_tables(&database), new_tables, "from version {version}");
        }
    }

    #[test]
    fn many_can_open_a_new_database_at_once() {
        for _ in 0..20 {
            let folder = TempDir::new().unwrap();
            thread::scope(|scope| {
                let opening: Vec<_> = (0..8)
                    .map(|_| scope.spawn(|| open_database(folder.path()).map(|_| ())))
                    .collect();
                for opened in opening {
                    opened.join().unwrap().unwrap();
                }
            });
        }
    }

    #[test]
    fn opening_waits_while_another_program_makes_the_database() {
        let folder = TempDir::new().unwrap();
        let mut other = Connection::open(folder.path().join(FILE_NAME)).unwrap();
        let behavior = TransactionBehavior::Exclusive;
        let making = other.transaction_with_behavior(behavior).unwrap();

        thread::scope(|scope| {
            let opening = scope.spawn(|| open_database(folder.path()).map(|_| ()));
            sleep(LONGEST_WAIT * 2);
            making.commit().unwrap();
            opening.join().unwrap().unwrap();
        });
    }

    #[test]
    fn no_step_ever_changes() {
        let fingerprints = STEPS.map(|step| {
            let hash = Sha256::digest(step.as_bytes());
            hash[..8]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        });

        assert_eq!(fingerprints, FINGERPRINTS);
    }

    fn save_with_version(folder: &Path, version: usize) {
        let connection = Connection::open(folder.join(FILE_NAME)).unwrap();
        for (number, step) in (1..).zip(&STEPS[..version]) {
            connection.execute_batch(step).unwrap();
            for saved in SAVED.iter().filter(|saved| saved.version == number) {
                connection.execute_batch(saved.insert).unwrap();
            }
        }
        connection
            .pragma_update(None, "user_version", version as u32)
            .unwrap();
    }

    fn read_tables(connection: &Connection) -> Vec<String> {
        let mut tables = connection
            .prepare("SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY name")
            .unwrap();
        let rows = tables.query_map([], |row| row.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    }
}
