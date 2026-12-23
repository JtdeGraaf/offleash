//! Finds files that usually change together with a changed file, but didn't this time.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::changes::FileChange;
use crate::git::{GitError, read_git};
use crate::settings::{HistorySettings, Settings};
use crate::version::Version;

/// Which files changed together in the commits before a branch left its base.
#[derive(Debug, Default)]
pub struct PastChanges {
    commits: Vec<HashSet<String>>,
}

/// A file that stayed the same while its companion changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingFile {
    pub path: String,
    /// The changed file it usually changes along with.
    pub companion: String,
    /// In how many of the commits that changed the companion it changed too.
    pub times_together: usize,
    pub times_changed: usize,
}

impl PastChanges {
    /// Generated files and documentation are left out, because they change along with everything.
    pub fn read(
        root: &Path,
        version: &Version,
        base: &str,
        settings: &Settings,
    ) -> Result<Self, GitError> {
        // A repository without a commit has no past.
        let Ok(start) = read_git(
            root,
            &["merge-base", "--end-of-options", base, version.tip()],
        ) else {
            return Ok(Self::default());
        };
        let log = read_git(
            root,
            &[
                "log",
                "--no-merges",
                "--no-renames",
                "--no-show-signature",
                "--format=%x01",
                "--name-only",
                "-z",
                &format!("--max-count={}", settings.history.commits),
                start.trim_end(),
            ],
        )?;
        let is_telling = |path: &&str| {
            !settings.generated_files.is_match(path) && !settings.file_kinds.docs.is_match(path)
        };
        let commits = log
            .split('\u{1}')
            .map(|commit| {
                let paths = commit.split(['\0', '\n']).filter(|path| !path.is_empty());
                paths.filter(is_telling).map(str::to_owned).collect()
            })
            // A commit of everything at once says nothing about what belongs together.
            .filter(|paths: &HashSet<String>| paths.len() <= settings.history.largest_commit)
            .collect();
        Ok(Self { commits })
    }

    /// The most certain ones first. A file with several changed companions is named once.
    pub fn find_missing(
        &self,
        root: &Path,
        version: &Version,
        changes: &[FileChange],
        settings: &HistorySettings,
    ) -> Vec<MissingFile> {
        let changed: HashSet<&str> = changes.iter().map(|change| change.path.as_str()).collect();
        let mut missing: Vec<MissingFile> = changes
            .iter()
            .flat_map(|change| self.companions_of(&change.path, settings))
            .filter(|one| !changed.contains(one.path.as_str()))
            .collect();
        missing.sort_by(|one, other| {
            let share = |file: &MissingFile| file.times_together as f64 / file.times_changed as f64;
            share(other)
                .total_cmp(&share(one))
                .then_with(|| other.times_together.cmp(&one.times_together))
                .then_with(|| one.path.cmp(&other.path))
                .then_with(|| one.companion.cmp(&other.companion))
        });
        let mut named = HashSet::new();
        missing.retain(|one| named.insert(one.path.clone()) && version.has_file(root, &one.path));
        missing
    }

    fn companions_of(&self, path: &str, settings: &HistorySettings) -> Vec<MissingFile> {
        let mut times_changed = 0;
        let mut times_together: HashMap<&str, usize> = HashMap::new();
        for commit in self.commits.iter().filter(|commit| commit.contains(path)) {
            times_changed += 1;
            for other in commit.iter().filter(|other| *other != path) {
                *times_together.entry(other).or_default() += 1;
            }
        }
        times_together
            .into_iter()
            .filter(|&(_, times)| {
                times >= settings.times_together
                    && times as f64 >= settings.share_together * times_changed as f64
            })
            .map(|(other, times)| MissingFile {
                path: other.to_owned(),
                companion: path.to_owned(),
                times_together: times,
                times_changed,
            })
            .collect()
    }
}
