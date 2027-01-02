//! Copies of a part of a repository, as it was and as it is now.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

use globset::GlobSet;
use sha2::{Digest as _, Sha256};
use thiserror::Error;

use crate::git::{GitError, read_git_with_names};
use crate::running::delete_after_stop;
use crate::version::Version;

/// How git calls a normal file. Links could lead out of the copy.
const FILE_MODES: [&str; 2] = ["100644", "100755"];

#[derive(Debug, Error)]
pub enum CopyError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error("the files could not be copied: {0}")]
    File(#[from] io::Error),
    #[error("the files are {0} bytes together, which is more than the limit")]
    TooLarge(u64),
}

/// Which files to copy.
#[derive(Debug, Clone, Copy)]
pub struct Part<'a> {
    /// From the top of the repository. Empty for everything.
    pub folder: &'a str,
    pub leave_out: &'a GlobSet,
    /// In bytes, of all files together.
    pub largest: u64,
}

/// One version in a folder of its own.
#[derive(Debug)]
pub struct Copy {
    folder: PathBuf,
    /// What each file was when it was copied.
    files: HashMap<String, Mark>,
}

/// Is another one when the file changed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    size: u64,
    /// Null for a file in git.
    written_at: Option<SystemTime>,
    /// What git calls this content. Null for a file on disk.
    id: Option<String>,
}

impl Copy {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            files: HashMap::new(),
        }
    }

    /// In the folder of an earlier copy. Only folders with a name from `kept` stay, such as installed packages.
    pub fn in_used_folder(folder: PathBuf, kept: &[String]) -> io::Result<Self> {
        if folder.exists() {
            delete_after_stop(|| empty_except(&folder, kept))?;
        }
        Ok(Self::new(folder))
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Is another one when one of these files is.
    pub fn mark_of(&self, is_wanted: impl Fn(&str) -> bool) -> String {
        let files = self.files.iter();
        let mut files: Vec<_> = files.filter(|(path, _)| is_wanted(path)).collect();
        files.sort_by_key(|(path, _)| *path);
        let mut hash = Sha256::new();
        for (path, mark) in files {
            hash.update(format!("{path}\0{mark:?}\0"));
        }
        let hash = hash.finalize();
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Only touches what changed since the last time. True when something did.
    pub fn update(
        &mut self,
        root: &Path,
        version: &Version,
        part: Part,
    ) -> Result<bool, CopyError> {
        let files = list_files(root, version, part)?;
        let size = files.values().map(|mark| mark.size).sum();
        if size > part.largest {
            return Err(CopyError::TooLarge(size));
        }
        let is_same = |path: &String| files.get(path) == self.files.get(path);
        let gone = self.files.keys().filter(|path| !files.contains_key(*path));
        let gone: Vec<String> = gone.cloned().collect();
        let changed: Vec<String> = files
            .keys()
            .filter(|path| !is_same(path))
            .cloned()
            .collect();
        if gone.is_empty() && changed.is_empty() {
            return Ok(false);
        }

        // Everything is copied again when this stops halfway.
        self.files.clear();
        for path in gone {
            fs::remove_file(self.folder.join(path))?;
        }
        self.copy(root, version, changed)?;
        self.files = files;
        Ok(true)
    }

    fn copy(&self, root: &Path, version: &Version, paths: Vec<String>) -> Result<(), CopyError> {
        let make_place = |path: &str| -> io::Result<PathBuf> {
            let file = self.folder.join(path);
            file.parent().map_or(Ok(()), fs::create_dir_all)?;
            Ok(file)
        };
        if *version == Version::Worktree {
            for path in paths {
                let file = make_place(&path)?;
                fs::copy(root.join(&path), &file)?;
                // Programs that build only look at what is newer than the last time. A file that can't change keeps its time.
                let copied = fs::File::options().write(true).open(&file);
                let _ = copied.and_then(|copied| copied.set_modified(SystemTime::now()));
            }
            return Ok(());
        }
        for (path, content) in version.read_files(root, paths)? {
            fs::write(make_place(&path)?, content)?;
        }
        Ok(())
    }
}

/// A link is deleted itself, and not what it leads to.
fn empty_except(folder: &Path, kept: &[String]) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            // Windows deletes a link to a folder like a folder.
            fs::remove_file(entry.path()).or_else(|_| fs::remove_dir(entry.path()))?;
        } else if !kept.iter().any(|name| entry.file_name() == name.as_str()) {
            empty_except(&entry.path(), kept)?;
        }
    }
    Ok(())
}

fn list_files(
    root: &Path,
    version: &Version,
    part: Part,
) -> Result<HashMap<String, Mark>, CopyError> {
    let is_wanted = |path: &str| {
        let is_inside = part.folder.is_empty() || Path::new(path).starts_with(part.folder);
        is_inside && stays_inside(path) && !part.leave_out.is_match(path)
    };
    let Version::Branch { commit, .. } = version else {
        let paths = version.list_files(root)?.into_iter();
        let files = paths.filter(|path| is_wanted(path)).filter_map(|path| {
            // It can be deleted and not committed yet.
            let about = fs::symlink_metadata(root.join(&path)).ok()?;
            let mark = Mark {
                size: about.len(),
                written_at: about.modified().ok(),
                id: None,
            };
            about.is_file().then_some((path, mark))
        });
        return Ok(files.collect());
    };
    let command = ["ls-tree", "-r", "-l", "-z", "--full-tree", commit];
    let listing = read_git_with_names(root, &command)?;
    let files = listing.split_terminator('\0').filter_map(|file| {
        // `<mode> blob <id> <size>`, a tab and the path.
        let (about, path) = file.split_once('\t')?;
        let mode = about.split(' ').next()?;
        let id = about.split(' ').nth(2)?.to_owned();
        let size = about.rsplit(' ').next()?.parse().ok()?;
        let mark = Mark {
            size,
            written_at: None,
            id: Some(id),
        };
        let is_wanted = FILE_MODES.contains(&mode) && is_wanted(path);
        is_wanted.then(|| (path.to_owned(), mark))
    });
    Ok(files.collect())
}

/// The path from the top of a copy, for one that starts in this folder of it. Null when it leads out of the copy.
pub fn find_inside(folder: &str, path: &str) -> Option<PathBuf> {
    let mut found = PathBuf::new();
    for part in Path::new(folder)
        .components()
        .chain(Path::new(path).components())
    {
        match part {
            Component::Normal(name) => found.push(name),
            Component::CurDir => {}
            Component::ParentDir if found.pop() => {}
            _ => return None,
        }
    }
    Some(found)
}

/// Whether there is a folder with this name somewhere. It is not looked for in folders with a name from `skipped`.
pub fn has_folder(folder: &Path, name: &str, skipped: &[String]) -> bool {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let folders = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
    let mut names = folders.map(|entry| entry.file_name());
    names.any(|inside| {
        inside == name
            || !skipped.iter().any(|skipped| inside == skipped.as_str())
                && has_folder(&folder.join(&inside), name, skipped)
    })
}

/// A commit made by hand can have names that lead to another folder, such as `..\..\file` on Windows.
fn stays_inside(path: &str) -> bool {
    let mut parts = Path::new(path).components();
    parts.all(|part| matches!(part, Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_that_stay_in_the_folder_are_used() {
        assert!(stays_inside("models/car..old.glb"));
        assert!(!stays_inside("../car.glb"));
        assert!(!stays_inside("models/../../car.glb"));
        assert!(!stays_inside("/car.glb"));
    }

    #[test]
    fn a_path_can_go_up_but_not_out_of_the_copy() {
        let inside = |folder, path| find_inside(folder, path).map(|path| path.with_extension(""));

        assert_eq!(
            inside("packages/web", "../../yarn.lock"),
            Some("yarn".into())
        );
        assert_eq!(inside("", "web/./shop"), Some("web/shop".into()));
        assert_eq!(inside("packages/web", "../../../yarn.lock"), None);
        assert_eq!(inside("", "/web"), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_has_more_ways_out() {
        assert!(!stays_inside(r"..\car.glb"));
        assert!(!stays_inside("C:car.glb"));
        assert!(!stays_inside(r"C:\car.glb"));
        assert!(!stays_inside(r"\\server\share\car.glb"));
    }
}
