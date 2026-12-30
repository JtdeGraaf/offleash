//! What came of an agent that checked its changes. It only counts what is gone from the code, not what the agent says.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension as _, params};
use sha2::{Digest as _, Sha256};

use crate::changes::FileChange;
use crate::database::DatabaseError;
use crate::notes::{NoteMatch, NotePlace, NoteStore, Verdict};

/// In lines that a note found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Check {
    pub fixed: usize,
    /// According to an agent.
    pub does_not_fit: usize,
    /// Nobody said anything about these.
    pub left: usize,
    /// The code changed after an agent last checked it.
    pub is_outdated: bool,
}

impl Check {
    pub fn matched(&self) -> usize {
        self.fixed + self.does_not_fit + self.left
    }
}

/// By note and path. Lines of one file are not told apart, because a line can change and still be found.
type Counts = BTreeMap<(i64, String), Count>;

#[derive(Clone, Copy, Default)]
struct Count {
    found: usize,
    fixed: usize,
}

struct LastCheck {
    base: String,
    fingerprint: String,
}

/// The same as long as the changes are.
pub(super) fn fingerprint_of(changes: &[FileChange]) -> String {
    let mut all: Vec<String> = changes
        .iter()
        .map(|change| format!("{}\0{}\n", change.path, change.fingerprint()))
        .collect();
    all.sort();
    let hash = Sha256::digest(all.concat());
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What is fewer than before is fixed.
fn count_again(mut counts: Counts, matches: &[NoteMatch]) -> Counts {
    let mut now: BTreeMap<(i64, String), usize> = BTreeMap::new();
    for found in matches {
        *now.entry((found.note, found.path.clone())).or_default() += 1;
    }
    for (key, count) in &mut counts {
        let found = now.remove(key).unwrap_or_default();
        count.fixed += count.found.saturating_sub(found);
        count.found = found;
    }
    counts.extend(
        now.into_iter()
            .map(|(key, found)| (key, Count { found, fixed: 0 })),
    );
    counts
}

impl NoteStore {
    /// An agent hears about these matches now. `matches` is everything in `changes` that a note finds. Compared with
    /// another base, a line can be gone without a fix, so then the count starts again.
    pub fn save_check(
        &mut self,
        place: &NotePlace,
        base: &str,
        matches: &[NoteMatch],
        changes: &[FileChange],
    ) -> Result<(), DatabaseError> {
        let checked = self.read_last_check(place)?;
        let is_first = checked.is_none_or(|checked| checked.base != base);
        let earlier = if is_first {
            Counts::new()
        } else {
            self.read_counts(place)?
        };
        let counts = count_again(earlier, matches);
        let branch = place.branch.as_deref().unwrap_or_default();
        let worktree = place.worktree.as_str();
        self.change(|connection| {
            connection.execute(
                "DELETE FROM note_checks WHERE worktree = ?1 AND branch = ?2",
                [worktree, branch],
            )?;
            for ((note, path), count) in counts {
                connection.execute(
                    "INSERT INTO note_checks (worktree, branch, note, path, found, fixed)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        worktree,
                        branch,
                        note,
                        path,
                        count.found as i64,
                        count.fixed as i64
                    ],
                )?;
            }
            connection.execute(
                "INSERT OR REPLACE INTO note_check_times (worktree, branch, base, fingerprint)
                 VALUES (?1, ?2, ?3, ?4)",
                params![worktree, branch, base, fingerprint_of(changes)],
            )?;
            Ok(())
        })
    }

    /// Null when no agent checked these changes, compared with this base.
    pub(super) fn read_check(
        &self,
        place: &NotePlace,
        base: &str,
        matches: &[NoteMatch],
        fingerprint: &str,
    ) -> Result<Option<Check>, DatabaseError> {
        let checked = self.read_last_check(place)?;
        let Some(checked) = checked.filter(|checked| checked.base == base) else {
            return Ok(None);
        };
        let counts = count_again(self.read_counts(place)?, matches);
        let count = |is_counted: fn(&Verdict) -> bool| {
            let matches = matches.iter();
            matches.filter(|found| is_counted(&found.verdict)).count()
        };
        Ok(Some(Check {
            fixed: counts.values().map(|count| count.fixed).sum(),
            does_not_fit: count(|verdict| matches!(verdict, Verdict::DoesNotFit(_))),
            left: count(|verdict| *verdict == Verdict::Nothing),
            is_outdated: checked.fingerprint != fingerprint,
        }))
    }

    fn read_last_check(&self, place: &NotePlace) -> Result<Option<LastCheck>, DatabaseError> {
        let checked = self.0.query_row(
            "SELECT base, fingerprint FROM note_check_times WHERE worktree = ?1 AND branch = ?2",
            [
                place.worktree.as_str(),
                place.branch.as_deref().unwrap_or_default(),
            ],
            |row| {
                Ok(LastCheck {
                    base: row.get(0)?,
                    fingerprint: row.get(1)?,
                })
            },
        );
        Ok(checked.optional()?)
    }

    fn read_counts(&self, place: &NotePlace) -> Result<Counts, DatabaseError> {
        let counts = self
            .0
            .prepare(
                "SELECT note, path, found, fixed FROM note_checks
                 WHERE worktree = ?1 AND branch = ?2",
            )?
            .query_map(
                [
                    place.worktree.as_str(),
                    place.branch.as_deref().unwrap_or_default(),
                ],
                |row| {
                    let (found, fixed): (i64, i64) = (row.get(2)?, row.get(3)?);
                    let count = Count {
                        found: found as usize,
                        fixed: fixed as usize,
                    };
                    Ok(((row.get(0)?, row.get(1)?), count))
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(counts)
    }
}
