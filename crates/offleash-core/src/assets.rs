//! Pictures and other files without lines, as they were and as they are now.

use std::path::Path;
use std::{fs, io};

use crate::changes::FileChange;
use crate::git::{GitError, read_git, run_git};
use crate::patch::Patch;
use crate::screen_thread::expect_slow_work_allowed;
use crate::settings::AssetSettings;
use crate::version::Version;

/// Git LFS leaves a small text in place of a large file, with its real size in it.
const POINTER_START: &[u8] = b"version https://git-lfs.github.com/spec/";
const POINTER_SIZE: &str = "size ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// Null for a new file, and for one that only got another name.
    pub before: Option<AssetFile>,
    /// Null for a deleted file.
    pub now: Option<AssetFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFile {
    /// In bytes.
    pub size: u64,
    /// Null for anything but a picture, and for one that is too large or not on this PC.
    pub picture: Option<Vec<u8>>,
}

/// Whether there is more to show of it than changed lines.
pub fn is_asset(change: &FileChange, settings: &AssetSettings) -> bool {
    settings.pictures.is_match(&change.path) || Patch::read(&change.patch).is_binary()
}

pub fn read_asset(
    root: &Path,
    version: &Version,
    change: &FileChange,
    settings: &AssetSettings,
) -> Result<Asset, GitError> {
    expect_slow_work_allowed();
    let patch = Patch::read(&change.patch);
    let ids = patch.content_ids();
    let is_picture = settings.pictures.is_match(&change.path);
    let largest = if is_picture {
        settings.largest_picture
    } else {
        0
    };
    let before = match ids.and_then(|(before, _)| before) {
        Some(id) => Some(read_from_git(root, id, largest)?),
        None => None,
    };
    let now = match (version, ids.and_then(|(_, now)| now)) {
        _ if patch.is_deleted_file() => None,
        (Version::Worktree, _) => read_from_disk(&root.join(&change.path), largest),
        (Version::Branch { .. }, Some(id)) => Some(read_from_git(root, id, largest)?),
        (Version::Branch { commit, .. }, None) => {
            let id = format!("{commit}:{}", change.path);
            Some(read_from_git(root, &id, largest)?)
        }
    };
    Ok(Asset { before, now })
}

fn read_from_git(root: &Path, id: &str, largest: u64) -> Result<AssetFile, GitError> {
    let answer = read_git(root, &["cat-file", "-s", id])?;
    let size = answer.trim_end().parse();
    let size = size.map_err(|_| GitError::NotUnderstood(answer))?;
    if size > largest {
        return Ok(AssetFile {
            size,
            picture: None,
        });
    }
    Ok(AssetFile::from(run_git(root, &["cat-file", "blob", id])?))
}

/// Null when it is gone by now, or another program keeps it to itself.
fn read_from_disk(file: &Path, largest: u64) -> Option<AssetFile> {
    let read = || -> io::Result<AssetFile> {
        let size = fs::metadata(file)?.len();
        if size > largest {
            return Ok(AssetFile {
                size,
                picture: None,
            });
        }
        Ok(AssetFile::from(fs::read(file)?))
    };
    read().ok()
}

impl From<Vec<u8>> for AssetFile {
    fn from(content: Vec<u8>) -> Self {
        match read_pointer(&content) {
            Some(size) => Self {
                size,
                picture: None,
            },
            None => Self {
                size: content.len() as u64,
                picture: Some(content),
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
