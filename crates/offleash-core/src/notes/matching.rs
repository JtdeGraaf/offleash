//! Finds the notes in new and changed lines.

use std::collections::{BTreeSet, HashMap, HashSet};

use rusqlite::params;

use crate::changes::FileChange;
use crate::database::DatabaseError;
use crate::notes::checks::{Check, fingerprint_of};
use crate::notes::{CommentedCode, Finder, IS_COMMENT_HERE, Note, NotePlace, NoteStore, Proposal};

/// A line that a note finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteMatch {
    pub note: i64,
    pub path: String,
    /// In the new code, counted from 1.
    pub line: usize,
    pub code: String,
    pub verdict: Verdict,
}

/// What was said about a line that a note finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Nothing,
    /// Why, in the words of an agent.
    DoesNotFit(String),
    /// By the user.
    Fine,
    /// An agent still has to handle a comment of the user on it that asks for the same.
    Asked,
}

impl NoteMatch {
    /// The same after an edit that only moves the line.
    pub(super) fn key(&self) -> &str {
        self.code.trim()
    }
}

/// Everything about the notes that the user or an agent has to know about these changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesInChanges {
    /// Those that count here, also without a match.
    pub notes: Vec<Note>,
    /// In the order of the changes.
    pub matches: Vec<NoteMatch>,
    /// Null when no agent looked.
    pub check: Option<Check>,
    pub proposals: Vec<Proposal>,
    /// The numbers of the comments that a note came of, or that one counts.
    pub remembered: BTreeSet<i64>,
}

impl NotesInChanges {
    pub fn find_note(&self, id: i64) -> Option<&Note> {
        self.notes.iter().find(|note| note.id == id)
    }

    /// Those that nobody said anything about.
    pub fn open_matches(&self) -> impl Iterator<Item = &NoteMatch> {
        let matches = self.matches.iter();
        matches.filter(|found| found.verdict == Verdict::Nothing)
    }
}

/// `base` is what the changes are compared with.
pub fn find_in_changes(
    store: &NoteStore,
    place: &NotePlace,
    base: &str,
    changes: &[FileChange],
) -> Result<NotesInChanges, DatabaseError> {
    let notes = store.read_for(&place.repository)?;
    let verdicts = store.read_verdicts(place)?;
    let mut matches = find_matches(&notes, changes);
    for found in &mut matches {
        let key = (found.note, found.path.clone(), found.key().to_owned());
        if let Some(verdict) = verdicts.get(&key) {
            found.verdict = verdict.clone();
        }
    }
    Ok(NotesInChanges {
        check: store.read_check(place, base, &matches, &fingerprint_of(changes))?,
        proposals: store.read_proposals(place)?,
        remembered: store.read_remembered(place)?,
        notes,
        matches,
    })
}

/// The first note that already finds the code of a comment. Without a line, a note about the same files says nothing.
pub fn find_same(notes: &[Note], code: &CommentedCode) -> Option<i64> {
    if code.lines.is_empty() {
        return None;
    }
    let finds =
        |note: &&Note| Finder::new(&note.pattern).is_ok_and(|finder| finder.finds_commented(code));
    notes.iter().find(finds).map(|note| note.id)
}

/// Code that nobody wrote by hand is left out.
fn find_matches(notes: &[Note], changes: &[FileChange]) -> Vec<NoteMatch> {
    // Each of them was checked before it was saved.
    let finders = notes.iter().filter_map(|note| {
        let finder = Finder::new(&note.pattern).ok()?;
        Some((note.id, finder))
    });
    let finders: Vec<(i64, Finder)> = finders.collect();
    if finders.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    for change in changes.iter().filter(|change| !change.is_generated) {
        for (line, code) in change.added_code() {
            let found = finders
                .iter()
                .filter(|(_, finder)| finder.finds(&change.path, code));
            matches.extend(found.map(|(note, _)| NoteMatch {
                note: *note,
                path: change.path.clone(),
                line,
                code: code.to_owned(),
                verdict: Verdict::Nothing,
            }));
        }
    }
    matches
}

type Verdicts = HashMap<(i64, String, String), Verdict>;

impl NoteStore {
    /// By note, path and code.
    fn read_verdicts(&self, place: &NotePlace) -> Result<Verdicts, DatabaseError> {
        let mut verdicts: Verdicts = self
            .0
            .prepare("SELECT note, path, code, reason FROM note_answers WHERE repository = ?1")?
            .query_map([&place.repository], |row| {
                let reason: Option<String> = row.get(3)?;
                let verdict = reason.map_or(Verdict::Fine, Verdict::DoesNotFit);
                Ok(((row.get(0)?, row.get(1)?, row.get(2)?), verdict))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let asked: HashSet<(i64, String, String)> = self
            .0
            .prepare(&format!(
                "SELECT note, path, code FROM note_times JOIN comments ON id = comment
                 WHERE {IS_COMMENT_HERE} AND closed_at IS NULL AND handled_at IS NULL
                     AND about = 'lines' AND side = 'new'"
            ))?
            .query_map(params![place.worktree.as_str(), place.branch], |row| {
                let code: String = row.get(2)?;
                Ok((row.get(0)?, row.get(1)?, code.trim().to_owned()))
            })?
            .collect::<rusqlite::Result<_>>()?;
        // The user can ask for it after all.
        verdicts.extend(asked.into_iter().map(|key| (key, Verdict::Asked)));
        Ok(verdicts)
    }
}
