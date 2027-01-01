//! What the user asked to change before. A note has a pattern that finds such code, so an agent can look for it before the
//! user has to say it again. A note can also be without a pattern: then agents only read it. The user writes or approves every pattern, and only the user changes or deletes a note.

mod checks;
mod fixes;
mod matching;
mod patterns;
mod sharing;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::SystemTime;

use rusqlite::{
    Connection, OptionalExtension as _, Row, TransactionBehavior, params, params_from_iter,
};

pub use crate::notes::checks::Check;
pub use crate::notes::fixes::{CommentedCode, find_commented_code, remember_fix};
pub use crate::notes::matching::{NoteMatch, NotesInChanges, Verdict, find_in_changes, find_same};
pub use crate::notes::patterns::{
    Finder, PatternProblem, Tried, TryError, WrittenPattern, try_pattern,
};
pub use crate::notes::sharing::{
    Import, NoteFilter, SharedNote, SharingError, name_of_repository, plan_import, read_notes,
    write_notes,
};

use crate::comments::{WorktreeKey, as_time, seconds_now};
use crate::database::{Database, DatabaseError, check_version, open_database, read_version};
use crate::git::GitError;
use crate::trust::find_repository;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: i64,
    /// What the user asked.
    pub text: String,
    pub pattern: WrittenPattern,
    /// The folder of the only repository it counts for. Null when it counts for all of them.
    pub repository: Option<String>,
    /// How often the user asked for it.
    pub times: usize,
    /// Null when no comment asked for it.
    pub last_asked_at: Option<SystemTime>,
    /// What changed the last time in this repository, with a sign in front of each line. Null when that is not known, or
    /// when it was in another repository: that can have code that has to stay there.
    pub fix: Option<String>,
    /// How often the user said that code is fine, since they last approved the pattern.
    pub fine_count: usize,
    pub proposed_pattern: ProposedPattern,
}

/// By an agent, for a note without a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProposedPattern {
    Nothing,
    /// It waits for the user.
    Waiting(WrittenPattern),
    Declined,
}

/// What the user approves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNote {
    pub text: String,
    pub pattern: WrittenPattern,
    /// Null for all repositories.
    pub repository: Option<String>,
}

/// What an agent wants to remember of a comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub comment: i64,
    pub text: String,
    pub pattern: WrittenPattern,
}

/// The changes that notes are looked for in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotePlace {
    /// The same for all worktrees of a repository.
    pub repository: String,
    pub worktree: WorktreeKey,
    /// Null when a commit is checked out.
    pub branch: Option<String>,
}

impl NotePlace {
    pub fn find(root: &Path, branch: Option<String>) -> Result<Self, GitError> {
        let worktree = WorktreeKey::find(root);
        Ok(Self {
            repository: find_repository(root)?.to_string_lossy().into_owned(),
            worktree: worktree.ok_or_else(|| GitError::NotAWorktree(root.to_owned()))?,
            branch,
        })
    }
}

/// The notes of all repositories, in the app's own data folder.
pub struct NoteStore(Database);

const COLUMNS: &str =
    "id, text, notes.pattern, notes.files, notes.repository, count(comment), max(asked_at),
     (SELECT count(*) FROM note_answers
      WHERE note = id AND reason IS NULL AND answered_at >= approved_at),
     proposed.pattern, proposed.files, proposed.is_declined";

/// With the worktree and the branch of a place. A comment without a branch is about what is in the worktree.
const IS_COMMENT_HERE: &str = "worktree = ?1 AND (branch IS NULL OR branch = ?2)";

impl NoteStore {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    /// A number that changes when another program or window saved something.
    pub fn version(&self) -> Result<i64, DatabaseError> {
        read_version(&self.0)
    }

    /// All of them, for the user to change. Without the earlier fixes.
    pub fn read_all(&self) -> Result<Vec<Note>, DatabaseError> {
        self.select("TRUE", None)
    }

    /// Those that count for a repository.
    pub fn read_for(&self, repository: &str) -> Result<Vec<Note>, DatabaseError> {
        let condition = "notes.repository IS NULL OR notes.repository = ?1";
        let mut notes = self.select(condition, Some(repository))?;
        let mut last_fix = self.0.prepare(
            "SELECT change FROM comment_fixes JOIN note_times USING (comment)
             WHERE note = ?1 AND repository = ?2 ORDER BY asked_at DESC, comment DESC LIMIT 1",
        )?;
        for note in &mut notes {
            let fix = last_fix.query_row(params![note.id, repository], |row| row.get(0));
            note.fix = fix.optional()?;
        }
        Ok(notes)
    }

    fn select(
        &self,
        condition: &str,
        repository: Option<&str>,
    ) -> Result<Vec<Note>, DatabaseError> {
        let mut statement = self.0.prepare(&format!(
            "SELECT {COLUMNS} FROM notes LEFT JOIN note_times ON note_times.note = id
             LEFT JOIN pattern_proposals AS proposed ON proposed.note = id
             WHERE {condition} GROUP BY id ORDER BY id"
        ))?;
        let notes = statement
            .query_map(params_from_iter(repository), read_note)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(notes)
    }

    /// The user approved it for this comment, so what an agent proposed for that is done.
    pub fn add(
        &mut self,
        note: &NewNote,
        comment: i64,
        repository: &str,
    ) -> Result<i64, DatabaseError> {
        self.change(|connection| {
            let id = insert_note(connection, note)?;
            count_comment(connection, id, comment, repository)?;
            forget_proposal(connection, comment)?;
            Ok(id)
        })
    }

    /// Those that no comment asked for.
    pub fn add_all(&mut self, notes: &[NewNote]) -> Result<(), DatabaseError> {
        self.change(|connection| {
            for note in notes {
                insert_note(connection, note)?;
            }
            Ok(())
        })
    }

    /// Nothing happens when the note has a pattern by now, or when the user declined one.
    pub fn propose_pattern(
        &mut self,
        note: i64,
        pattern: &WrittenPattern,
    ) -> Result<(), DatabaseError> {
        self.change(|connection| {
            connection.execute(
                "INSERT INTO pattern_proposals (note, pattern, files, is_declined)
                 SELECT id, ?2, ?3, 0 FROM notes WHERE id = ?1 AND pattern = ''
                 ON CONFLICT DO UPDATE SET pattern = excluded.pattern, files = excluded.files
                 WHERE is_declined = 0",
                params![note, pattern.code, pattern.files],
            )?;
            Ok(())
        })
    }

    pub fn decline_pattern(&mut self, note: i64) -> Result<(), DatabaseError> {
        self.change(|connection| {
            connection.execute(
                "UPDATE pattern_proposals SET is_declined = 1 WHERE note = ?1",
                [note],
            )?;
            Ok(())
        })
    }

    /// The user asked for the same in another comment. One comment only counts once.
    pub fn ask_again(
        &mut self,
        note: i64,
        comment: i64,
        repository: &str,
    ) -> Result<(), DatabaseError> {
        self.change(|connection| {
            count_comment(connection, note, comment, repository)?;
            forget_proposal(connection, comment)
        })
    }

    /// The user changed it. What was fixed with another pattern says nothing about this one.
    pub fn edit(&mut self, id: i64, note: &NewNote) -> Result<(), DatabaseError> {
        self.change(|connection| {
            connection.execute("DELETE FROM pattern_proposals WHERE note = ?1", [id])?;
            connection.execute(
                "DELETE FROM note_checks WHERE note = ?1 AND EXISTS (
                     SELECT 1 FROM notes WHERE id = ?1 AND (pattern <> ?2 OR files <> ?3)
                 )",
                params![id, note.pattern.code, note.pattern.files],
            )?;
            connection.execute(
                "UPDATE notes SET text = ?2, pattern = ?3, files = ?4, repository = ?5,
                                  approved_at = ?6
                 WHERE id = ?1",
                params![
                    id,
                    note.text,
                    note.pattern.code,
                    note.pattern.files,
                    note.repository,
                    // Everything the user said until now was about the earlier one.
                    seconds_now() + 1
                ],
            )?;
            Ok(())
        })
    }

    /// The pattern is right, also after all the code that was fine.
    pub fn keep(&mut self, id: i64) -> Result<(), DatabaseError> {
        self.change(|connection| {
            connection.execute(
                "UPDATE notes SET approved_at = ?2 WHERE id = ?1",
                params![id, seconds_now() + 1],
            )?;
            Ok(())
        })
    }

    /// With everything that was said about it.
    pub fn delete(&mut self, id: i64) -> Result<(), DatabaseError> {
        self.change(|connection| {
            for table in [
                "note_times",
                "note_answers",
                "note_checks",
                "pattern_proposals",
            ] {
                connection.execute(&format!("DELETE FROM {table} WHERE note = ?1"), [id])?;
            }
            connection.execute("DELETE FROM notes WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    /// It takes the place of an earlier one. Nothing happens when the user decided about the comment already.
    pub fn propose(&mut self, proposal: &Proposal) -> Result<(), DatabaseError> {
        self.change(|connection| {
            connection.execute(
                "INSERT INTO note_proposals (comment, text, pattern, files, is_declined)
                 SELECT ?1, ?2, ?3, ?4, 0
                 WHERE NOT EXISTS (SELECT 1 FROM note_times WHERE comment = ?1)
                 ON CONFLICT DO UPDATE
                 SET text = excluded.text, pattern = excluded.pattern, files = excluded.files
                 WHERE is_declined = 0",
                params![
                    proposal.comment,
                    proposal.text,
                    proposal.pattern.code,
                    proposal.pattern.files
                ],
            )?;
            Ok(())
        })
    }

    /// The user doesn't want to remember this comment.
    pub fn decline(&mut self, comment: i64) -> Result<(), DatabaseError> {
        self.change(|connection| {
            connection.execute(
                "INSERT INTO note_proposals (comment, text, pattern, files, is_declined)
                 VALUES (?1, '', '', '', 1)
                 ON CONFLICT DO UPDATE SET is_declined = 1",
                [comment],
            )?;
            Ok(())
        })
    }

    /// The user wants to remember it after all.
    pub fn allow_proposal(&mut self, comment: i64) -> Result<(), DatabaseError> {
        self.change(|connection| {
            connection.execute(
                "DELETE FROM note_proposals WHERE comment = ?1 AND is_declined = 1",
                [comment],
            )?;
            Ok(())
        })
    }

    pub fn is_declined(&self, comment: i64) -> Result<bool, DatabaseError> {
        let is_declined = self.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM note_proposals WHERE comment = ?1 AND is_declined = 1)",
            [comment],
            |row| row.get(0),
        );
        Ok(is_declined?)
    }

    /// Whether a note came of it, or counts it.
    pub fn is_remembered(&self, comment: i64) -> Result<bool, DatabaseError> {
        let is_remembered = self.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM note_times WHERE comment = ?1)",
            [comment],
            |row| row.get(0),
        );
        Ok(is_remembered?)
    }

    /// Whether it was remembered, declined, or waits for the user.
    pub fn is_known(&self, comment: i64) -> Result<bool, DatabaseError> {
        let is_known = self.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM note_proposals WHERE comment = ?1)
                 OR EXISTS (SELECT 1 FROM note_times WHERE comment = ?1)",
            [comment],
            |row| row.get(0),
        );
        Ok(is_known?)
    }

    /// Those for the comments on these changes.
    pub fn read_proposals(&self, place: &NotePlace) -> Result<Vec<Proposal>, DatabaseError> {
        let proposals = self
            .0
            .prepare(&format!(
                "SELECT comment, note_proposals.text, pattern, files
                 FROM note_proposals JOIN comments ON id = comment
                 WHERE {IS_COMMENT_HERE} AND is_declined = 0 ORDER BY comment"
            ))?
            .query_map(params![place.worktree.as_str(), place.branch], |row| {
                Ok(Proposal {
                    comment: row.get(0)?,
                    text: row.get(1)?,
                    pattern: WrittenPattern {
                        code: row.get(2)?,
                        files: row.get(3)?,
                    },
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(proposals)
    }

    /// The comments on these changes that are remembered.
    fn read_remembered(&self, place: &NotePlace) -> Result<BTreeSet<i64>, DatabaseError> {
        let remembered = self
            .0
            .prepare(&format!(
                "SELECT comment FROM note_times JOIN comments ON id = comment WHERE {IS_COMMENT_HERE}"
            ))?
            .query_map(params![place.worktree.as_str(), place.branch], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(remembered)
    }

    /// The user says that this code is fine. An agent can't say anything else about it any more.
    pub fn say_fine(&mut self, repository: &str, found: &NoteMatch) -> Result<(), DatabaseError> {
        self.change(|connection| {
            connection.execute(
                "INSERT OR REPLACE INTO note_answers (note, repository, path, code, reason, answered_at)
                 VALUES (?1, ?2, ?3, ?4, NULL, ?5)",
                params![found.note, repository, found.path, found.key(), seconds_now()],
            )?;
            Ok(())
        })
    }

    /// An agent says why a note doesn't fit. The user still sees it.
    pub fn say_does_not_fit(
        &mut self,
        repository: &str,
        found: &NoteMatch,
        reason: &str,
    ) -> Result<(), DatabaseError> {
        self.change(|connection| {
            connection.execute(
                "INSERT INTO note_answers (note, repository, path, code, reason, answered_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT DO UPDATE SET reason = excluded.reason, answered_at = excluded.answered_at
                 WHERE note_answers.reason IS NOT NULL",
                params![
                    found.note,
                    repository,
                    found.path,
                    found.key(),
                    reason,
                    seconds_now()
                ],
            )?;
            Ok(())
        })
    }

    /// All of it, or nothing when it fails.
    fn change<T>(
        &mut self,
        change: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, DatabaseError> {
        check_version(&self.0)?;
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = change(&transaction)?;
        transaction.commit()?;
        Ok(changed)
    }
}

fn insert_note(connection: &Connection, note: &NewNote) -> rusqlite::Result<i64> {
    connection.execute(
        "INSERT INTO notes (text, pattern, files, repository, approved_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            note.text,
            note.pattern.code,
            note.pattern.files,
            note.repository,
            seconds_now()
        ],
    )?;
    Ok(connection.last_insert_rowid())
}

/// Nothing happens when the note was deleted in the meantime.
fn count_comment(
    connection: &Connection,
    note: i64,
    comment: i64,
    repository: &str,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT OR IGNORE INTO note_times (note, comment, repository, asked_at)
         SELECT ?1, id, ?3, created_at FROM comments
         WHERE id = ?2 AND EXISTS (SELECT 1 FROM notes WHERE id = ?1)",
        params![note, comment, repository],
    )?;
    Ok(())
}

fn forget_proposal(connection: &Connection, comment: i64) -> rusqlite::Result<()> {
    connection.execute("DELETE FROM note_proposals WHERE comment = ?1", [comment])?;
    Ok(())
}

fn read_note(row: &Row) -> rusqlite::Result<Note> {
    let (times, fine_count): (i64, i64) = (row.get(5)?, row.get(7)?);
    Ok(Note {
        id: row.get(0)?,
        text: row.get(1)?,
        pattern: WrittenPattern {
            code: row.get(2)?,
            files: row.get(3)?,
        },
        repository: row.get(4)?,
        times: times as usize,
        last_asked_at: row.get::<_, Option<i64>>(6)?.map(as_time),
        fix: None,
        fine_count: fine_count as usize,
        proposed_pattern: read_proposed_pattern(row)?,
    })
}

fn read_proposed_pattern(row: &Row) -> rusqlite::Result<ProposedPattern> {
    let is_declined: Option<bool> = row.get(10)?;
    Ok(match is_declined {
        None => ProposedPattern::Nothing,
        Some(true) => ProposedPattern::Declined,
        Some(false) => ProposedPattern::Waiting(WrittenPattern {
            code: row.get(8)?,
            files: row.get(9)?,
        }),
    })
}
