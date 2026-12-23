//! Which code of a repository to look at: the files on disk, or a branch as git has it.

use std::collections::BTreeSet;
use std::path::Path;
use std::{fs, io};

use rayon::prelude::*;

use crate::files::list_files;
use crate::git::{GitError, read_git, run_git, run_git_with_input};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Version {
    /// The files on disk, also what is not committed.
    Worktree,
    /// A branch that is not checked out, as it was when it was opened.
    Branch { name: String, commit: String },
}

impl Version {
    pub fn of_branch(root: &Path, name: &str) -> Result<Self, GitError> {
        let commit = format!("{name}^{{commit}}");
        let commit = read_git(
            root,
            &["rev-parse", "--verify", "--end-of-options", &commit],
        )?;
        Ok(Self::Branch {
            name: name.to_owned(),
            commit: commit.trim_end().to_owned(),
        })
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
        let listing = read_git(
            root,
            &["ls-tree", "-r", "-z", "--name-only", "--full-tree", commit],
        )?;
        let files: BTreeSet<&str> = listing.split_terminator('\0').collect();
        Ok(files.into_iter().map(str::to_owned).collect())
    }

    pub fn has_file(&self, root: &Path, path: &str) -> bool {
        match self {
            Self::Worktree => root.join(path).is_file(),
            Self::Branch { commit, .. } => {
                run_git(root, &["cat-file", "-e", &format!("{commit}:{path}")]).is_ok()
            }
        }
    }

    pub fn read_file(&self, root: &Path, path: &str) -> io::Result<Vec<u8>> {
        match self {
            Self::Worktree => fs::read(root.join(path)),
            Self::Branch { commit, .. } => {
                run_git(root, &["cat-file", "blob", &format!("{commit}:{path}")])
                    .map_err(io::Error::other)
            }
        }
    }

    /// Leaves out files that are gone, such as one that was deleted but not committed.
    pub(crate) fn read_files(
        &self,
        root: &Path,
        paths: Vec<String>,
    ) -> Result<Vec<(String, Vec<u8>)>, GitError> {
        let Self::Branch { commit, .. } = self else {
            let read = |path: String| {
                let content = fs::read(root.join(&path)).ok()?;
                Some((path, content))
            };
            return Ok(paths.into_par_iter().filter_map(read).collect());
        };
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
        if heading.ends_with(" missing") {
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
