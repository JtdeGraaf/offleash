use std::collections::HashSet;

use crate::changes::FileChange;
use crate::groups::quiet::{Edit, read_edits};
use crate::index::Index;
use crate::patch::{LineKind, Patch};
use crate::previews::is_looked_at;
use crate::settings::Settings;

/// What a file is for, which decides where it goes in a review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileKind {
    Code,
    Test,
    /// Belongs next to code, such as a database script or a style sheet.
    BesideCode,
    Generated,
    /// Such as a picture.
    Asset,
    Translations,
    Docs,
    Settings,
}

/// A changed file with everything needed to find out what it belongs to.
pub(super) struct ChangedFile<'a> {
    pub path: &'a str,
    pub kind: FileKind,
    /// In a top folder with what the user sees, such as `frontend`.
    pub is_on_screen_side: bool,
    /// The language family. Null for a file the index can't read.
    pub family: Option<&'a str>,
    pub edits: Vec<Edit>,
    pub is_new_or_gone: bool,
    /// Changed lines.
    pub line_count: usize,
    /// All names in the file, and the ones in changed lines.
    pub words: HashSet<&'a str>,
    pub changed_words: HashSet<&'a str>,
}

impl<'a> ChangedFile<'a> {
    pub fn read(change: &'a FileChange, index: &'a Index, settings: &Settings) -> Self {
        let patch = Patch::read(&change.patch);
        let language = index.language_of(&change.path);
        let is_new_or_gone = patch.is_new_file() || patch.is_deleted_file();
        let mut words = HashSet::new();
        let mut changed_words = HashSet::new();
        for line in patch.lines() {
            let line_words = words_in(line.text);
            if line.kind != LineKind::Same {
                changed_words.extend(line_words.clone());
            }
            if line.kind != LineKind::Removed {
                words.extend(line_words);
            }
        }
        let line_count = patch.changed_lines().count();
        let kinds = &settings.file_kinds;
        Self {
            path: &change.path,
            kind: find_kind(change, index, line_count > 0, settings),
            is_on_screen_side: kinds.screen_folders.is_match(top_folder_of(&change.path)),
            family: language.map(|language| language.family.as_str()),
            edits: if is_new_or_gone {
                Vec::new()
            } else {
                read_edits(&patch, language, &settings.grouping.repeated_edits)
            },
            is_new_or_gone,
            line_count,
            words,
            changed_words,
        }
    }

    pub fn folders(&self) -> Vec<&'a str> {
        let mut parts: Vec<&str> = self.path.split('/').collect();
        parts.pop();
        parts
    }

    pub fn top_folder(&self) -> &'a str {
        top_folder_of(self.path)
    }

    pub fn name(&self) -> &'a str {
        self.path.rsplit('/').next().unwrap_or(self.path)
    }

    /// The file name up to the first dot.
    pub fn stem(&self) -> &'a str {
        let name = self.name();
        match name.split_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem,
            _ => name,
        }
    }

    pub fn is_code(&self) -> bool {
        self.kind == FileKind::Code
    }

    pub fn is_test(&self) -> bool {
        self.kind == FileKind::Test
    }
}

fn top_folder_of(path: &str) -> &str {
    path.split_once('/')
        .map_or("", |(top_folder, _)| top_folder)
}

fn find_kind(change: &FileChange, index: &Index, has_text: bool, settings: &Settings) -> FileKind {
    let kinds = &settings.file_kinds;
    let path = change.path.as_str();
    if change.is_generated {
        return FileKind::Generated;
    }
    if is_looked_at(change, &settings.previews) {
        return FileKind::Asset;
    }
    if index.is_test_file(path) {
        return FileKind::Test;
    }
    // By its extension: a deleted file is not in the index and is still code.
    if index.language_of(path).is_some() {
        return FileKind::Code;
    }
    if kinds.translations.is_match(path) {
        FileKind::Translations
    } else if kinds.beside_code.is_match(path) {
        FileKind::BesideCode
    } else if kinds.docs.is_match(path) {
        FileKind::Docs
    } else if kinds.settings.is_match(path) || !has_text {
        FileKind::Settings
    } else {
        FileKind::BesideCode
    }
}

fn words_in(text: &str) -> impl Iterator<Item = &str> + Clone {
    text.split(|character: char| !character.is_alphanumeric() && character != '_')
        .filter(|word| !word.is_empty())
}
