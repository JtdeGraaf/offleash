use globset::GlobSet;
use regex::Regex;
use serde::Deserialize;

use super::{read_file_patterns, read_pattern};

/// How changes are split into groups. The defaults come from trying them on 20 real changes in four languages.
/// A weight or share of 1 is all of it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct GroupingSettings {
    pub size: GroupSize,
    pub likeness: Likeness,
    pub mentions: MentionSettings,
    pub tests: TestSettings,
    pub repeated_edits: RepeatedEdits,
    pub names: GroupNames,
    pub database_scripts: DatabaseScripts,
    /// How much rather to go on reading with something the last file uses.
    pub pull_of_last: f64,
}

/// Changed lines are counted without tests.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct GroupSize {
    /// The most lines in a group is between these two.
    pub smallest_limit: f64,
    pub largest_limit: f64,
    pub groups_to_aim_for: f64,
    /// A file counts together with its tests.
    pub most_files: f64,
    /// Groups with fewer lines go to their best neighbour.
    pub small_group: f64,
    /// How much too large that neighbour may get.
    pub room_for_small: f64,
}

/// When two groups are alike enough to become one.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Likeness {
    pub least: f64,
    pub least_for_small: f64,
    /// Frontend and backend are read apart.
    pub weight_across_sides: f64,
    pub weight_of_test: f64,
    /// The average alone never joins a chain, the strongest link alone joins everything.
    pub weight_of_average: f64,
    /// For files in the same folder, one step apart, two steps, and so on. More steps count as nothing.
    pub by_folder_steps: Vec<f64>,
    /// Folders that say nothing about how close two files are.
    pub layout_folders: Vec<String>,
}

/// What a name says about the file that declares it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct MentionSettings {
    /// A name in unchanged code says less about the change.
    pub weight_in_unchanged_code: f64,
    pub shortest_name: usize,
    /// A name declared in more files says nothing about which one is meant.
    pub most_declaring_files: usize,
}

/// How to find the code a test is about.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TestSettings {
    pub shortest_name: usize,
    /// How many times more a test has to mention one file than the next to belong to it.
    pub clearly_more: f64,
    /// How a class is called that has the only code of an interface.
    pub implementation_ending: String,
}

/// The same small edit in many files.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RepeatedEdits {
    pub fewest_files: usize,
    /// In lines. A longer edit is always worth reading.
    pub longest: usize,
    /// What starts and ends text in code.
    pub quotes: Vec<char>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct GroupNames {
    /// Share of the lines a file needs to be the only one in the name.
    pub share_of_one_file: f64,
    pub share_of_folder: f64,
    /// A folder that at least this share of the files is in says nothing.
    pub share_of_common_folder: f64,
    /// With fewer files no folder counts as common.
    pub fewest_files_for_common_folder: usize,
}

/// A script goes with the class named like its table.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct DatabaseScripts {
    #[serde(deserialize_with = "read_file_patterns")]
    pub files: GlobSet,
    /// Finds the name of a table, in the first group.
    #[serde(deserialize_with = "read_pattern")]
    pub table_pattern: Regex,
    pub comment_start: String,
    pub weight_of_table: f64,
}
