//! Pictures and other files without lines, as they were and as they are now.

mod content;

use std::path::Path;

use crate::assets::content::{Content, Contents};
use crate::changes::FileChange;
use crate::git::GitError;
use crate::patch::Patch;
use crate::settings::AssetSettings;
use crate::version::Version;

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
    let is_picture = settings.pictures.is_match(&change.path);
    let largest = if is_picture {
        settings.largest_picture
    } else {
        0
    };
    let Contents { before, now } = Contents::read(root, version, change, largest)?;
    Ok(Asset {
        before: before.map(AssetFile::from),
        now: now.map(AssetFile::from),
    })
}

impl From<Content> for AssetFile {
    fn from(content: Content) -> Self {
        Self {
            size: content.size,
            picture: content.bytes,
        }
    }
}
