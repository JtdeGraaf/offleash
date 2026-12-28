use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::SystemTime;

use rusqlite::{Connection, params};

use crate::changes::FileChange;
use crate::comments::{WorktreeKey, as_time, seconds_now};
use crate::database::{Database, DatabaseError, check_version, open_database};
use crate::patch::{Between, patch_between};

const DELETE_MARK: &str =
    "DELETE FROM reviewed_files WHERE worktree = ?1 AND comparison = ?2 AND path = ?3";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewState {
    ToReview,
    Reviewed,
    /// It was reviewed, but the change is different now.
    ChangedSince,
}

/// Which files of a worktree the user has reviewed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedFiles {
    /// What each change looked like when it was reviewed, by path.
    changes: HashMap<String, ReviewedChange>,
    /// The path and fingerprint of what was reviewed when the same branch was compared with another one.
    with_other_bases: HashSet<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReviewedChange {
    fingerprint: String,
    /// Null when it was reviewed with a version of Offleash that didn't keep it.
    patch: Option<String>,
}

impl From<&FileChange> for ReviewedChange {
    fn from(change: &FileChange) -> Self {
        Self {
            fingerprint: change.fingerprint(),
            patch: Some(change.patch.clone()),
        }
    }
}

/// What was known about some files before their marks changed, to go back to that.
#[derive(Clone)]
pub struct EarlierMarks(Vec<EarlierMark>);

impl EarlierMarks {
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|mark| mark.path.as_str())
    }
}

#[derive(Clone)]
struct EarlierMark {
    path: String,
    reviewed: Option<ReviewedChange>,
    with_other_base: Option<(String, String)>,
}

impl ReviewedFiles {
    pub fn state_of(&self, change: &FileChange) -> ReviewState {
        let key = key_of(change);
        let reviewed = self.changes.get(&change.path);
        if reviewed.is_some_and(|reviewed| reviewed.fingerprint == key.1) {
            return ReviewState::Reviewed;
        }
        // Such as after the branch below was merged. The very same change needs no second look.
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
        let between = patch_between(&change.path, reviewed, &change.patch, lines_around_change);
        let Between::Patch(patch) = between else {
            return None;
        };
        Some(FileChange {
            patch,
            ..change.clone()
        })
    }

    pub fn mark(&mut self, changes: &[FileChange]) -> EarlierMarks {
        let earlier = self.marks_of(changes);
        for change in changes {
            self.changes.insert(change.path.clone(), change.into());
        }
        earlier
    }

    pub fn unmark(&mut self, changes: &[FileChange]) -> EarlierMarks {
        let earlier = self.marks_of(changes);
        for change in changes {
            self.changes.remove(&change.path);
            self.with_other_bases.remove(&key_of(change));
        }
        earlier
    }

    /// Returns what was there until now.
    pub fn put_back(&mut self, earlier: EarlierMarks) -> EarlierMarks {
        let marks = earlier.0.into_iter().map(|mark| {
            let replaced = match mark.reviewed {
                Some(reviewed) => self.changes.insert(mark.path.clone(), reviewed),
                None => self.changes.remove(&mark.path),
            };
            self.with_other_bases.extend(mark.with_other_base);
            EarlierMark {
                path: mark.path,
                reviewed: replaced,
                with_other_base: None,
            }
        });
        EarlierMarks(marks.collect())
    }

    fn marks_of(&self, changes: &[FileChange]) -> EarlierMarks {
        let marks = changes.iter().map(|change| EarlierMark {
            path: change.path.clone(),
            reviewed: self.changes.get(&change.path).cloned(),
            with_other_base: self.with_other_bases.get(&key_of(change)).cloned(),
        });
        EarlierMarks(marks.collect())
    }
}

fn key_of(change: &FileChange) -> (String, String) {
    (change.path.clone(), change.fingerprint())
}

/// Where the reviewed files of one branch and base are kept.
pub struct ReviewedStore {
    database: Database,
    worktree: WorktreeKey,
    /// What the names of all comparisons of this branch start with.
    start: String,
    comparison: String,
}

impl ReviewedStore {
    /// Every branch and base has its own marks. `branch` is null when a commit is checked out.
    pub fn open(
        data_folder: &Path,
        worktree: WorktreeKey,
        branch: Option<&str>,
        base: &str,
    ) -> Result<Self, DatabaseError> {
        let start = start_of_comparison(branch);
        Ok(Self {
            database: open_database(data_folder)?,
            worktree,
            comparison: format!("{start}{base}"),
            start,
        })
    }

    pub fn read(&self) -> Result<ReviewedFiles, DatabaseError> {
        let changes = self
            .database
            .prepare(
                "SELECT path, fingerprint, patch FROM reviewed_files
                 WHERE worktree = ?1 AND comparison = ?2",
            )?
            .query_map([self.worktree.as_str(), &self.comparison], |row| {
                let change = ReviewedChange {
                    fingerprint: row.get(1)?,
                    patch: row.get(2)?,
                };
                Ok((row.get(0)?, change))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let with_other_bases = self
            .database
            .prepare(
                "SELECT path, fingerprint FROM reviewed_files
                 WHERE worktree = ?1 AND comparison <> ?2 AND substr(comparison, 1, length(?3)) = ?3",
            )?
            .query_map(
                [self.worktree.as_str(), &self.comparison, &self.start],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ReviewedFiles {
            changes,
            with_other_bases,
        })
    }

    /// All of them, or none when it fails.
    pub fn mark(&mut self, changes: &[FileChange]) -> Result<(), DatabaseError> {
        check_version(&self.database)?;
        let transaction = self.database.transaction()?;
        for change in changes {
            save_mark(
                &transaction,
                &self.worktree,
                &self.comparison,
                &change.path,
                &change.into(),
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// What was known before `mark`. All of it, or nothing when it fails.
    pub fn put_back(&mut self, earlier: &EarlierMarks) -> Result<(), DatabaseError> {
        check_version(&self.database)?;
        let transaction = self.database.transaction()?;
        for mark in &earlier.0 {
            match &mark.reviewed {
                Some(reviewed) => {
                    save_mark(
                        &transaction,
                        &self.worktree,
                        &self.comparison,
                        &mark.path,
                        reviewed,
                    )?;
                }
                None => {
                    transaction.execute(
                        DELETE_MARK,
                        params![self.worktree.as_str(), self.comparison, mark.path],
                    )?;
                }
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// All of them, or none when it fails.
    pub fn unmark(&mut self, changes: &[FileChange]) -> Result<(), DatabaseError> {
        check_version(&self.database)?;
        let transaction = self.database.transaction()?;
        for change in changes {
            transaction.execute(
                DELETE_MARK,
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
        Ok(())
    }
}

fn save_mark(
    database: &Connection,
    worktree: &WorktreeKey,
    comparison: &str,
    path: &str,
    reviewed: &ReviewedChange,
) -> rusqlite::Result<usize> {
    database.execute(
        "INSERT OR REPLACE INTO reviewed_files (worktree, comparison, path, fingerprint, patch)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            worktree.as_str(),
            comparison,
            path,
            reviewed.fingerprint,
            reviewed.patch
        ],
    )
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
pub(crate) fn start_of_comparison(branch: Option<&str>) -> String {
    match branch {
        Some(branch) => format!("{branch} since "),
        None => "since ".to_owned(),
    }
}
