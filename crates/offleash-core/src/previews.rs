//! What a reader sees of a file besides its changed lines, such as a picture as it was and as it is now.
//!
//! A new type of file needs a module with a function that reads it, a line in `FILE_TYPES`, and its
//! patterns in the settings. The function reads one version of the file. Comparing and showing is the
//! same for all types.

mod content;
mod godot_scene;
mod picture;
mod tree;

use std::path::Path;

use crate::changes::FileChange;
use crate::git::GitError;
use crate::patch::Patch;
use crate::previews::content::{Content, Contents};
pub use crate::previews::picture::Picture;
pub use crate::previews::tree::{PartChange, PartFate, PropertyChange};
use crate::previews::tree::{Tree, compare};
use crate::settings::{PreviewSettings, PreviewedType};
use crate::version::Version;

/// The first one that fits a file is used.
const FILE_TYPES: &[FileType] = &[
    FileType {
        name: "picture",
        reader: Reader::Picture(picture::read),
    },
    FileType {
        name: "godotScene",
        reader: Reader::Tree(godot_scene::read),
    },
];

struct FileType {
    /// The same as in the settings.
    name: &'static str,
    reader: Reader,
}

/// Reads one version of a file from its path and content. It gives null when it can't be read.
#[derive(Clone, Copy)]
enum Reader {
    /// For files that are looked at instead of read.
    Picture(fn(&str, Vec<u8>) -> Option<Picture>),
    /// For files with parts in parts. Its lines are there to read as well.
    Tree(fn(&str, Vec<u8>) -> Option<Tree>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    /// Null for the side where there is no file, and for how it was when it only got another name.
    Files {
        before: Option<PreviewedFile>,
        now: Option<PreviewedFile>,
    },
    /// The parts that changed. Null when one of the versions can't be read.
    Tree(Option<Vec<PartChange>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewedFile {
    /// In bytes.
    pub size: u64,
    /// Null for a file that has none, is too large or is not on this PC.
    pub picture: Option<Picture>,
}

/// How something looked before, and how it looks now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// Null for something new.
    pub before: Option<Picture>,
    /// Null for something that is gone.
    pub now: Option<Picture>,
}

impl Rendered {
    pub fn looks_the_same(&self) -> bool {
        self.before == self.now
    }
}

/// Whether a file is looked at instead of read. Every file that git calls binary is.
pub fn is_looked_at(change: &FileChange, settings: &PreviewSettings) -> bool {
    has_picture(&change.path, settings) || Patch::read(&change.patch).is_binary()
}

pub fn has_picture(path: &str, settings: &PreviewSettings) -> bool {
    find_type(path, settings).is_some_and(|(reader, _)| matches!(reader, Reader::Picture(_)))
}

/// Whether there is more to show of it than its lines.
pub fn has_preview(change: &FileChange, settings: &PreviewSettings) -> bool {
    has_tree(&change.path, settings) || is_looked_at(change, settings)
}

pub fn has_tree(path: &str, settings: &PreviewSettings) -> bool {
    find_type(path, settings).is_some_and(|(reader, _)| matches!(reader, Reader::Tree(_)))
}

pub fn read_preview(
    root: &Path,
    version: &Version,
    change: &FileChange,
    settings: &PreviewSettings,
) -> Result<Preview, GitError> {
    let found = find_type(&change.path, settings);
    let largest = found.map_or(0, |(_, limits)| limits.largest_file);
    let contents = Contents::read(root, version, change, largest)?;
    let read_picture = match found {
        Some((Reader::Picture(read), _)) => Some(read),
        Some((Reader::Tree(read), _)) => {
            let read = |bytes| read(&change.path, bytes);
            return Ok(Preview::Tree(compare_trees(contents, read)));
        }
        None => None,
    };
    let show = |content: Content| PreviewedFile {
        size: content.size,
        picture: read_picture.and_then(|read| read(&change.path, content.bytes?)),
    };
    Ok(Preview::Files {
        before: contents.before.map(show),
        now: contents.now.map(show),
    })
}

/// Null when one of them can't be read.
fn compare_trees(
    contents: Contents,
    read: impl Fn(Vec<u8>) -> Option<Tree>,
) -> Option<Vec<PartChange>> {
    let read_side = |content: Option<Content>| match content {
        Some(content) => read(content.bytes?),
        None => Some(Tree::default()),
    };
    Some(compare(
        &read_side(contents.before)?,
        &read_side(contents.now)?,
    ))
}

/// Null when there is only its size to tell.
fn find_type<'a>(path: &str, settings: &'a PreviewSettings) -> Option<(Reader, &'a PreviewedType)> {
    FILE_TYPES.iter().find_map(|file_type| {
        let limits = settings.types.get(file_type.name)?;
        limits
            .files
            .is_match(path)
            .then_some((file_type.reader, limits))
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::Value;

    use super::*;

    #[test]
    fn every_type_is_in_the_settings() {
        let defaults: Value =
            serde_json::from_str(include_str!("../default-settings.json")).unwrap();
        let in_settings = defaults["previews"]["types"].as_object().unwrap().keys();
        let in_settings: BTreeSet<&str> = in_settings.map(String::as_str).collect();
        let known: BTreeSet<&str> = FILE_TYPES.iter().map(|one| one.name).collect();

        assert_eq!(known, in_settings);
    }
}
