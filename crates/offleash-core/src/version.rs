//! Which code of a repository to look at: the files on disk, or a branch as git has it.

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use rayon::prelude::*;

use crate::disk::{is_file_on_disk, read_from_disk};
use crate::files::list_files;
use crate::git::{GitError, find_commit, read_git, read_git_names, run_git, run_git_with_input};
use crate::screen_thread::expect_slow_work_allowed;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Version {
    /// The files on disk, also what is not committed.
    Worktree,
    /// A branch that is not checked out, as it was when it was opened.
    Branch { name: String, commit: String },
}

/// A version, and the branch it is compared with.
#[derive(Debug, Clone, Copy)]
pub struct Compared<'a> {
    pub root: &'a Path,
    pub version: &'a Version,
    pub base: &'a str,
}

impl Compared<'_> {
    pub(crate) fn find_start(&self) -> Result<Option<String>, GitError> {
        self.version.find_start(self.root, self.base)
    }

    /// The version it is compared with. Null when there is none.
    pub(crate) fn find_before(&self) -> Result<Option<Version>, GitError> {
        let start = self.find_start()?;
        Ok(start.map(|commit| Version::Branch {
            name: self.base.to_owned(),
            commit,
        }))
    }
}

impl Version {
    pub fn of_branch(root: &Path, name: &str) -> Result<Self, GitError> {
        Ok(Self::Branch {
            name: name.to_owned(),
            commit: find_commit(root, name)?,
        })
    }

    /// The last commit it has in common with `base`. Null when they have nothing in common, or there is no commit yet.
    pub(crate) fn find_start(&self, root: &Path, base: &str) -> Result<Option<String>, GitError> {
        let base = match find_commit(root, base) {
            // Nothing is committed in this repository yet.
            Err(GitError::NotFound(name)) if name == "HEAD" => return Ok(None),
            commit => commit?,
        };
        match read_git(root, &["merge-base", &base, self.tip()]) {
            Ok(commit) => Ok(Some(commit.trim_end().to_owned())),
            // Git says nothing when there is no such commit.
            Err(GitError::Failed(reason)) if reason.is_empty() => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Null for the files on disk.
    pub fn branch(&self) -> Option<&str> {
        match self {
            Self::Worktree => None,
            Self::Branch { name, .. } => Some(name),
        }
    }

    /// The latest commit in it.
    pub fn tip(&self) -> &str {
        match self {
            Self::Worktree => "HEAD",
            Self::Branch { commit, .. } => commit,
        }
    }

    /// Every file git knows, and on disk also what it would add.
    pub fn list_files(&self, root: &Path) -> Result<Vec<String>, GitError> {
        let Self::Branch { commit, .. } = self else {
            return list_files(root);
        };
        let listing = read_git_names(
            root,
            &["ls-tree", "-r", "-z", "--name-only", "--full-tree", commit],
        )?;
        let files: BTreeSet<String> = listing.into_iter().collect();
        Ok(files.into_iter().collect())
    }

    pub fn has_file(&self, root: &Path, path: &str) -> bool {
        match self {
            Self::Worktree => is_file_on_disk(root, path),
            Self::Branch { commit, .. } => {
                run_git(root, &["cat-file", "-e", &format!("{commit}:{path}")]).is_ok()
            }
        }
    }

    pub fn read_file(&self, root: &Path, path: &str) -> io::Result<Vec<u8>> {
        expect_slow_work_allowed();
        match self {
            Self::Worktree => read_from_disk(root, path),
            Self::Branch { commit, .. } => {
                run_git(root, &["cat-file", "blob", &format!("{commit}:{path}")])
                    .map_err(io::Error::other)
            }
        }
    }

    /// Leaves out files that are gone, such as one that was deleted but not committed.
    pub fn read_files(
        &self,
        root: &Path,
        paths: Vec<String>,
    ) -> Result<Vec<(String, Vec<u8>)>, GitError> {
        expect_slow_work_allowed();
        let Self::Branch { commit, .. } = self else {
            let read = |path: String| {
                let content = read_from_disk(root, &path).ok()?;
                Some((path, content))
            };
            return Ok(paths.into_par_iter().filter_map(read).collect());
        };
        // Git reads one name for each line.
        let paths: Vec<String> = paths
            .into_iter()
            .filter(|path| !path.contains('\n'))
            .collect();
        let asked: String = paths
            .iter()
            .map(|path| format!("{commit}:{path}\n"))
            .collect();
        // One git for all files. One for each would take minutes.
        let answer = run_git_with_input(root, &["cat-file", "--batch"], asked)?;
        read_batch(&answer, paths).ok_or_else(|| GitError::Failed("cat-file --batch".to_owned()))
    }
}

/// Every file is `<id> blob <size>`, a new line, its content and a new line. Null when git answered something else.
fn read_batch(mut answer: &[u8], paths: Vec<String>) -> Option<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    for path in paths {
        let end = answer.iter().position(|&byte| byte == b'\n')?;
        let heading = String::from_utf8_lossy(&answer[..end]);
        answer = &answer[end + 1..];
        // Newer versions of git say so for a repository inside this one.
        if heading.ends_with(" missing") || heading.ends_with(" submodule") {
            continue;
        }
        let mut parts = heading.rsplit(' ');
        let size: usize = parts.next()?.parse().ok()?;
        let content = answer.get(..size)?;
        // A repository inside this one is no file.
        if parts.next()? == "blob" {
            files.push((path, content.to_vec()));
        }
        answer = answer.get(size + 1..)?;
    }
    Some(files)
}
