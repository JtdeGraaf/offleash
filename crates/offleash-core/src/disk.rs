//! Reads files of a worktree, and nothing outside it. The code in a worktree can come from anybody.

use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use crate::platform::with_slashes;

/// For a link that is the path it leads to, as git keeps it. The file behind it can be anywhere on the PC.
pub(crate) fn read_from_disk(root: &Path, path: &str) -> io::Result<Vec<u8>> {
    let file = find_inside(root, path)?;
    if is_link(&file) {
        let target = fs::read_link(file)?;
        return Ok(with_slashes(&target.to_string_lossy()).into_bytes());
    }
    fs::read(file)
}

/// Of the link itself when it is one.
pub(crate) fn read_about(root: &Path, path: &str) -> io::Result<fs::Metadata> {
    fs::symlink_metadata(find_inside(root, path)?)
}

pub(crate) fn is_file_on_disk(root: &Path, path: &str) -> bool {
    read_about(root, path).is_ok_and(|about| about.is_file() || about.is_symlink())
}

/// Fails when a folder on the way is a link, because its files are not in this worktree.
fn find_inside(root: &Path, path: &str) -> io::Result<PathBuf> {
    let mut found = root.to_owned();
    for part in Path::new(path).components() {
        if !matches!(part, Component::Normal(_)) || (found != root && is_link(&found)) {
            return Err(io::ErrorKind::NotFound.into());
        }
        found.push(part);
    }
    Ok(found)
}

fn is_link(file: &Path) -> bool {
    fs::symlink_metadata(file).is_ok_and(|about| about.is_symlink())
}
