//! How big the change in a worktree is, without reading its code.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::disk::{read_about, read_from_disk};
use crate::git::{GitError, find_commit, read_git_names};
use crate::inbox::Worktree;
use crate::settings::Settings;
use crate::version::Version;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeSize {
    /// Without the generated ones, just like the lines.
    pub files: usize,
    pub added: usize,
    pub removed: usize,
}

/// The sizes that are known, by the folder of the worktree.
#[derive(Debug, Clone, Default)]
pub struct ChangeSizes(HashMap<PathBuf, KnownSize>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct KnownSize {
    /// As it was then.
    worktree: Worktree,
    /// The latest one of its base, which moves when something is merged.
    base_commit: String,
    size: ChangeSize,
}

impl ChangeSizes {
    /// Only counts what is different from `before`, because there can be a hundred worktrees. One that can't be read
    /// has no size.
    pub fn read(worktrees: &[&Worktree], before: &Self, settings: &Settings) -> Self {
        let sizes = worktrees.par_iter().filter_map(|worktree| {
            let base_commit = find_commit(&worktree.path, &worktree.base).ok()?;
            let known = before
                .0
                .get(&worktree.path)
                .filter(|known| known.worktree == **worktree && known.base_commit == base_commit);
            let size = match known {
                Some(known) => known.size,
                None => read_change_size(&worktree.path, &worktree.base, settings).ok()?,
            };
            let known = KnownSize {
                worktree: (*worktree).clone(),
                base_commit,
                size,
            };
            Some((worktree.path.clone(), known))
        });
        Self(sizes.collect())
    }

    pub fn of(&self, worktree: &Worktree) -> Option<ChangeSize> {
        Some(self.0.get(&worktree.path)?.size)
    }
}

/// Everything since the worktree left `base`: committed, edited and new files.
pub fn read_change_size(
    root: &Path,
    base: &str,
    settings: &Settings,
) -> Result<ChangeSize, GitError> {
    let mut size = ChangeSize::default();
    // Without a commit yet everything is new, and git knows none of it.
    if let Some(start) = Version::Worktree.find_start(root, base)? {
        let counts = [
            "diff",
            "--numstat",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            &start,
            "--",
        ];
        for (path, added, removed) in read_counts(&read_git_names(root, &counts)?) {
            if !settings.generated_files.is_match(path) {
                size.files += 1;
                size.added += added;
                size.removed += removed;
            }
        }
    }
    let new_files = read_git_names(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    for path in new_files {
        // One that ends like a folder is another repository inside this one.
        if !path.ends_with('/') && !settings.generated_files.is_match(&path) {
            size.files += 1;
            size.added += count_lines(root, &path, settings.largest_new_file);
        }
    }
    Ok(size)
}

/// The path of each file, with its added and removed lines. Git writes `added⇥removed⇥path`. A renamed file has no path
/// there, and its old and new path come after it.
fn read_counts(parts: &[String]) -> Vec<(&str, usize, usize)> {
    let mut counts = Vec::new();
    let mut parts = parts.iter();
    while let Some(part) = parts.next() {
        let mut columns = part.splitn(3, '\t');
        // A file without lines, such as a picture, has a dash.
        let mut next_count = || columns.next().and_then(|count| count.parse().ok());
        let (added, removed) = (
            next_count().unwrap_or_default(),
            next_count().unwrap_or_default(),
        );
        let path = match columns.next() {
            Some("") => parts.nth(1).map(String::as_str),
            path => path,
        };
        counts.extend(path.map(|path| (path, added, removed)));
    }
    counts
}

/// Zero for a file without text, one that is too large, and one that is gone by now.
fn count_lines(root: &Path, path: &str, largest: u64) -> usize {
    let is_small =
        read_about(root, path).is_ok_and(|about| !about.is_dir() && about.len() <= largest);
    let content = is_small.then(|| read_from_disk(root, path).ok()).flatten();
    let content = content.unwrap_or_default();
    if content.contains(&0) {
        return 0;
    }
    content.split_inclusive(|byte| *byte == b'\n').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_file_counts_once_under_its_new_name() {
        let parts = ["3\t1\ta.rs", "2\t0\t", "old.rs", "new.rs", "-\t-\tlogo.png"];
        let parts = parts.map(str::to_owned);

        assert_eq!(
            read_counts(&parts),
            [("a.rs", 3, 1), ("new.rs", 2, 0), ("logo.png", 0, 0)]
        );
    }
}
