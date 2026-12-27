//! Reads whole files from git and from disk.

use std::io;
use std::path::Path;

use crate::changes::FileChange;
use crate::disk::{read_about, read_from_disk};
use crate::git::{GitError, read_git, run_git};
use crate::patch::Patch;
use crate::screen_thread::expect_slow_work_allowed;
use crate::version::Version;

/// Git LFS leaves a small text in place of a large file, with its real size in it.
const POINTER_START: &[u8] = b"version https://git-lfs.github.com/spec/";
const POINTER_SIZE: &str = "size ";

/// A changed file as it was and as it is now.
pub struct Contents {
    /// Null for a new file, and for one that only got another name.
    pub before: Option<Content>,
    /// Null for a deleted file.
    pub now: Option<Content>,
}

pub struct Content {
    /// In bytes.
    pub size: u64,
    /// Null for a file that is too large or not on this PC.
    pub bytes: Option<Vec<u8>>,
}

impl Contents {
    pub fn read(
        root: &Path,
        version: &Version,
        change: &FileChange,
        largest: u64,
    ) -> Result<Self, GitError> {
        expect_slow_work_allowed();
        let patch = Patch::read(&change.patch);
        let ids = patch.content_ids();
        let before = match ids.and_then(|(before, _)| before) {
            Some(id) => Some(read_from_git(root, id, largest)?),
            None => None,
        };
        let now = match (version, ids.and_then(|(_, now)| now)) {
            _ if patch.is_deleted_file() => None,
            (Version::Worktree, _) => read_now(root, &change.path, largest),
            (Version::Branch { .. }, Some(id)) => Some(read_from_git(root, id, largest)?),
            (Version::Branch { commit, .. }, None) => {
                let id = format!("{commit}:{}", change.path);
                Some(read_from_git(root, &id, largest)?)
            }
        };
        Ok(Self { before, now })
    }
}

fn read_from_git(root: &Path, id: &str, largest: u64) -> Result<Content, GitError> {
    let answer = read_git(root, &["cat-file", "-s", id])?;
    let size = answer.trim_end().parse();
    let size = size.map_err(|_| GitError::NotUnderstood(answer))?;
    if size > largest {
        return Ok(Content { size, bytes: None });
    }
    Ok(Content::from(run_git(root, &["cat-file", "blob", id])?))
}

/// Null when it is gone by now, or another program keeps it to itself.
fn read_now(root: &Path, path: &str, largest: u64) -> Option<Content> {
    let read = || -> io::Result<Content> {
        let size = read_about(root, path)?.len();
        if size > largest {
            return Ok(Content { size, bytes: None });
        }
        Ok(Content::from(read_from_disk(root, path)?))
    };
    read().ok()
}

impl From<Vec<u8>> for Content {
    fn from(content: Vec<u8>) -> Self {
        match read_pointer(&content) {
            Some(size) => Self { size, bytes: None },
            None => Self {
                size: content.len() as u64,
                bytes: Some(content),
            },
        }
    }
}

/// The size of the file it stands for. Null for a real file.
fn read_pointer(content: &[u8]) -> Option<u64> {
    if !content.starts_with(POINTER_START) {
        return None;
    }
    let text = str::from_utf8(content).ok()?;
    let mut sizes = text
        .lines()
        .filter_map(|line| line.strip_prefix(POINTER_SIZE));
    sizes.next()?.parse().ok()
}
