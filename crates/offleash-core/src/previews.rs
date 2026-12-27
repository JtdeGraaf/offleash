//! What a reader sees of a file besides its changed lines, such as a picture as it was and as it is now.
//!
//! A new type of file needs a module with a function that reads it, a line in `FILE_TYPES`, and its
//! patterns in the settings. The function reads one version of the file. Comparing and showing is the
//! same for all types.

mod content;
mod picture;
pub mod tree;

use std::path::Path;

use crate::changes::FileChange;
use crate::git::GitError;
use crate::patch::Patch;
use crate::previews::content::{Content, Contents};
pub use crate::previews::picture::Picture;
use crate::settings::{PreviewSettings, PreviewedType};
use crate::version::Version;

/// The first one that fits a file is used.
const FILE_TYPES: &[FileType] = &[FileType {
    name: "picture",
    reader: Reader::Picture(picture::read),
}];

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    /// Null for the side where there is no file, and for how it was when it only got another name.
    Files {
        before: Option<PreviewedFile>,
        now: Option<PreviewedFile>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewedFile {
    /// In bytes.
    pub size: u64,
    /// Null for a file that has none, is too large or is not on this PC.
    pub picture: Option<Picture>,
}

/// Whether a file is looked at instead of read. Every file that git calls binary is.
pub fn is_looked_at(change: &FileChange, settings: &PreviewSettings) -> bool {
    has_picture(&change.path, settings) || Patch::read(&change.patch).is_binary()
}

pub fn has_picture(path: &str, settings: &PreviewSettings) -> bool {
    find_type(path, settings).is_some_and(|(reader, _)| matches!(reader, Reader::Picture(_)))
}

pub fn read_preview(
    root: &Path,
    version: &Version,
    change: &FileChange,
    settings: &PreviewSettings,
) -> Result<Preview, GitError> {
    let found = find_type(&change.path, settings);
    let largest = found.map_or(0, |(_, limits)| limits.largest_file);
    let Contents { before, now } = Contents::read(root, version, change, largest)?;
    let show = |content: Content| PreviewedFile {
        size: content.size,
        picture: match found {
            Some((Reader::Picture(read), _)) => {
                content.bytes.and_then(|bytes| read(&change.path, bytes))
            }
            None => None,
        },
    };
    Ok(Preview::Files {
        before: before.map(show),
        now: now.map(show),
    })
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
