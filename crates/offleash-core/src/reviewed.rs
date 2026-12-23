use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::SystemTime;

use rusqlite::{Connection, params};

use crate::changes::FileChange;
use crate::comments::{WorktreeKey, as_time, seconds_now};
use crate::database::{DatabaseError, check_version, open_database};
use crate::patch::patch_between;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewState {
    ToReview,
    Reviewed,
    /// It was reviewed, but the change is different now.
    ChangedSince,
}

/// Which files of a worktree the user has reviewed.
pub struct ReviewedFiles {
    connection: Connection,
    worktree: WorktreeKey,
    /// What the names of all comparisons of this branch start with.
    start: String,
    comparison: String,
    /// What each change looked like when it was reviewed, by path.
    changes: HashMap<String, ReviewedChange>,
    /// The path and fingerprint of what was reviewed when the same branch was compared with another one.
    with_other_bases: HashSet<(String, String)>,
}

struct ReviewedChange {
    fingerprint: String,
    /// Null when it was reviewed with a version of Offleash that didn't keep it.
    patch: Option<String>,
}

impl ReviewedFiles {
    /// Every branch and base has its own marks. `branch` is null when a commit is checked out.
    pub fn open(
        data_folder: &Path,
        worktree: WorktreeKey,
        branch: Option<&str>,
        base: &str,
    ) -> Result<Self, DatabaseError> {
        let connection = open_database(data_folder)?;
        let start = start_of_comparison(branch);
        let comparison = format!("{start}{base}");
        let changes = connection
            .prepare(
                "SELECT path, fingerprint, patch FROM reviewed_files
                 WHERE worktree = ?1 AND comparison = ?2",
            )?
            .query_map([worktree.as_str(), &comparison], |row| {
                let change = ReviewedChange {
                    fingerprint: row.get(1)?,
                    patch: row.get(2)?,
                };
                Ok((row.get(0)?, change))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let with_other_bases = connection
            .prepare(
                "SELECT path, fingerprint FROM reviewed_files
                 WHERE worktree = ?1 AND comparison <> ?2 AND substr(comparison, 1, length(?3)) = ?3",
            )?
            .query_map([worktree.as_str(), &comparison, &start], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            connection,
            worktree,
            start,
            comparison,
            changes,
            with_other_bases,
        })
    }

    pub fn state_of(&self, change: &FileChange) -> ReviewState {
        let fingerprint = change.fingerprint();
        let reviewed = self.changes.get(&change.path);
        if reviewed.is_some_and(|reviewed| reviewed.fingerprint == fingerprint) {
            return ReviewState::Reviewed;
        }
        // Such as after the branch below was merged. The very same change needs no second look.
        let key = (change.path.clone(), fingerprint);
        if self.with_other_bases.contains(&key) {
            return ReviewState::Reviewed;
        }
        match reviewed {
            None => ReviewState::ToReview,
            Some(_) => ReviewState::ChangedSince,
        }
    }

    /// The same file with only what is new since it was reviewed. Null when that isn't known.
    pub fn since_review(
        &self,
        change: &FileChange,
        lines_around_change: usize,
    ) -> Option<FileChange> {
        if self.state_of(change) != ReviewState::ChangedSince {
            return None;
        }
        let reviewed = self.changes.get(&change.path)?.patch.as_ref()?;
        let patch = patch_between(&change.path, reviewed, &change.patch, lines_around_change)?;
        Some(FileChange {
            patch,
            ..change.clone()
        })
    }

    /// All of them, or none when it fails.
    pub fn mark(&mut self, changes: &[&FileChange]) -> Result<(), DatabaseError> {
        let marked: Vec<(String, ReviewedChange)> = changes
            .iter()
            .map(|change| {
                let reviewed = ReviewedChange {
                    fingerprint: change.fingerprint(),
                    patch: Some(change.patch.clone()),
                };
                (change.path.clone(), reviewed)
            })
            .collect();
        check_version(&self.connection)?;
        let transaction = self.connection.transaction()?;
        for (path, reviewed) in &marked {
            transaction.execute(
                "INSERT OR REPLACE INTO reviewed_files (worktree, comparison, path, fingerprint, patch)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    self.worktree.as_str(),
                    self.comparison,
                    path,
                    reviewed.fingerprint,
                    reviewed.patch
                ],
            )?;
        }
        transaction.commit()?;
        self.changes.extend(marked);
        Ok(())
    }

    /// All of them, or none when it fails.
    pub fn unmark(&mut self, changes: &[&FileChange]) -> Result<(), DatabaseError> {
        check_version(&self.connection)?;
        let transaction = self.connection.transaction()?;
        for change in changes {
            transaction.execute(
                "DELETE FROM reviewed_files WHERE worktree = ?1 AND comparison = ?2 AND path = ?3",
                params![self.worktree.as_str(), self.comparison, change.path],
            )?;
            // The same change would count as reviewed because of its other marks.
            transaction.execute(
                "DELETE FROM reviewed_files WHERE worktree = ?1 AND path = ?2 AND fingerprint = ?3
                 AND substr(comparison, 1, length(?4)) = ?4",
                params![
                    self.worktree.as_str(),
                    change.path,
                    change.fingerprint(),
                    self.start
                ],
            )?;
        }
        transaction.commit()?;
        for change in changes {
            self.changes.remove(&change.path);
            let key = (change.path.clone(), change.fingerprint());
            self.with_other_bases.remove(&key);
        }
        Ok(())
    }
}

/// How far the review of a branch was when it was last on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub reviewed: usize,
    /// Without the generated ones.
    pub files: usize,
}

/// By worktree and branch, with when it was on screen. The branch is empty when a commit was checked out.
pub type ProgressByBranch = HashMap<(WorktreeKey, String), (Progress, SystemTime)>;

pub fn save_progress(
    data_folder: &Path,
    worktree: &WorktreeKey,
    branch: Option<&str>,
    progress: Progress,
) -> Result<(), DatabaseError> {
    open_database(data_folder)?.execute(
        "INSERT OR REPLACE INTO review_progress (worktree, branch, reviewed, files, seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            worktree.as_str(),
            branch.unwrap_or_default(),
            progress.reviewed as i64,
            progress.files as i64,
            seconds_now()
        ],
    )?;
    Ok(())
}

pub fn read_progress(data_folder: &Path) -> Result<ProgressByBranch, DatabaseError> {
    let progress = open_database(data_folder)?
        .prepare("SELECT worktree, branch, reviewed, files, seen_at FROM review_progress")?
        .query_map([], |row| {
            let progress = Progress {
                reviewed: row.get::<_, i64>(2)? as usize,
                files: row.get::<_, i64>(3)? as usize,
            };
            let key = (WorktreeKey::from_saved(row.get(0)?), row.get(1)?);
            Ok((key, (progress, as_time(row.get(4)?))))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(progress)
}

/// No branch has a space in its name, so this never fits another one.
fn start_of_comparison(branch: Option<&str>) -> String {
    match branch {
        Some(branch) => format!("{branch} since "),
        None => "since ".to_owned(),
    }
}
