//! Programs with a window of their own, which the user can try in both versions.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::PathBuf;

use globset::GlobSet;
use regex::Regex;
use serde::{Deserialize, Deserializer};

use crate::settings::read_file_patterns;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct DesktopSettings {
    /// For each of the commands before it starts.
    pub longest_build_seconds: u64,
    /// Until it has a window.
    pub longest_start_seconds: u64,
    pub longest_step_seconds: u64,
    pub steps_per_second: NonZeroU32,
    pub shown_log_lines: usize,
    /// A program gets a window as large as its picture, but not smaller than this.
    pub smallest_window: SmallestWindow,
    /// What was built for a program stays this long after the user tried it.
    pub longest_kept_days: u64,
    /// How Offleash finds a program by itself, by name. The user can add others.
    pub kinds: BTreeMap<String, DesktopKind>,
    /// What the user set up. A repository that has one here is not searched.
    pub programs: Vec<OwnDesktopProgram>,
}

/// In pixels of a screen that isn't scaled.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SmallestWindow {
    pub width: u16,
    pub height: u16,
}

/// Programs that are all built and started in the same way.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct DesktopKind {
    /// Its project file. The program is in the same folder.
    #[serde(deserialize_with = "read_file_patterns")]
    pub project: GlobSet,
    /// Patterns that are all in that file when it is a program with a window.
    #[serde(deserialize_with = "read_patterns")]
    pub has: Vec<Regex>,
    /// A file that has to be there too, from the same folder. Empty when there is none.
    pub beside: String,
    pub run: RunSettings,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct OwnDesktopProgram {
    pub repository: PathBuf,
    /// Of the program, from the top of the repository.
    pub folder: String,
    /// Each version starts with a copy of what is in here, as if it is the folder of the user. Null to start with nothing.
    #[serde(default)]
    pub starts_with: Option<PathBuf>,
    pub run: RunSettings,
}

/// `{copy}` in it stands for the folder with the copy of the repository, and `{work}` for one with the files from `renderers`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RunSettings {
    /// Commands that run one after the other when the code changed, such as to build it.
    pub prepare: Vec<Vec<String>>,
    pub start: Vec<String>,
    pub environment: BTreeMap<String, String>,
    /// Folders in the repository that stay when a copy is used again, such as what was built.
    pub kept_folders: Vec<String>,
    /// The program gets a folder of the user that is empty. These are the ones that it still needs from the real one: the
    /// variable that tells where it is, and its place when that is not set.
    pub needed_folders: BTreeMap<String, String>,
}

fn read_patterns<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Regex>, D::Error> {
    let patterns = Vec::<String>::deserialize(deserializer)?.into_iter();
    let patterns = patterns.map(|pattern| Regex::new(&pattern).map_err(serde::de::Error::custom));
    patterns.collect()
}
