//! Notes in a file, to take them to another PC or give them to someone else. A repository is in it by its name, because
//! its folder is another one there, and says who the user is.

use std::collections::BTreeSet;
use std::path::Path;
use std::{fs, io};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::notes::{Finder, NewNote, Note, PatternProblem, WrittenPattern};

const FORMAT: u32 = 1;

#[derive(Debug, Error)]
pub enum SharingError {
    #[error("the file could not be read or written: {0}")]
    File(#[from] io::Error),
    #[error("this is not a file with notes of Offleash: {0}")]
    NotNotes(#[from] serde_json::Error),
    #[error("the file was made by a newer version of Offleash")]
    TooNew,
    #[error("a note in the file has no text")]
    NoText,
    #[error("the pattern of \"{text}\" can't be used: {problem}")]
    Pattern {
        text: String,
        problem: PatternProblem,
    },
}

#[derive(Serialize, Deserialize)]
struct NotesFile {
    format: u32,
    notes: Vec<SharedNote>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedNote {
    text: String,
    /// Empty when it has none yet.
    pattern: String,
    files: String,
    /// The name of its folder. Null for all repositories.
    #[serde(deserialize_with = "Option::deserialize")]
    repository: Option<String>,
}

/// Which notes the user looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteFilter {
    All,
    /// Those that count for all repositories.
    Global,
    /// By its folder.
    Repository(String),
}

impl NoteFilter {
    pub fn fits(&self, note: &Note) -> bool {
        match self {
            Self::All => true,
            Self::Global => note.repository.is_none(),
            Self::Repository(folder) => note.repository.as_ref() == Some(folder),
        }
    }
}

/// What comes of a file when the user goes on with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Import {
    pub new: Vec<NewNote>,
    /// How many the user has already.
    pub known: usize,
    /// The names of the repositories that are not known here. Their notes are left out.
    pub unknown_repositories: BTreeSet<String>,
}

/// The last part of the folder of a repository.
pub fn name_of_repository(folder: &str) -> &str {
    folder.rsplit(['/', '\\']).next().unwrap_or(folder)
}

pub fn write_notes<'a>(
    file: &Path,
    notes: impl Iterator<Item = &'a Note>,
) -> Result<(), SharingError> {
    let notes = notes.map(|note| SharedNote {
        text: note.text.clone(),
        pattern: note.pattern.code.clone(),
        files: note.pattern.files.clone(),
        repository: note
            .repository
            .as_deref()
            .map(|folder| name_of_repository(folder).to_owned()),
    });
    let notes = NotesFile {
        format: FORMAT,
        notes: notes.collect(),
    };
    Ok(fs::write(file, serde_json::to_string_pretty(&notes)?)?)
}

/// Nothing of a file with a mistake is used.
pub fn read_notes(file: &Path) -> Result<Vec<SharedNote>, SharingError> {
    let read: serde_json::Value = serde_json::from_str(&fs::read_to_string(file)?)?;
    // Another format can look different everywhere else.
    let format = read.get("format").and_then(serde_json::Value::as_u64);
    if format.is_some_and(|format| format > u64::from(FORMAT)) {
        return Err(SharingError::TooNew);
    }
    let NotesFile { mut notes, .. } = serde_json::from_value(read)?;
    for note in &mut notes {
        note.text = note.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if note.text.is_empty() {
            return Err(SharingError::NoText);
        }
        let pattern = WrittenPattern {
            code: note.pattern.clone(),
            files: note.files.clone(),
        };
        if pattern.has_code() {
            Finder::new(&pattern).map_err(|problem| SharingError::Pattern {
                text: note.text.clone(),
                problem,
            })?;
        }
    }
    Ok(notes)
}

/// `into` is what the user looks at. With all notes, each one goes to the repository with the same name, when there is
/// exactly one in `repositories`.
pub fn plan_import(
    shared: &[SharedNote],
    known: &[Note],
    repositories: &[String],
    into: &NoteFilter,
) -> Import {
    let find_repository = |name: &str| {
        let mut same = repositories
            .iter()
            .filter(|folder| name_of_repository(folder) == name);
        same.next().filter(|_| same.next().is_none())
    };
    let mut import = Import::default();
    for note in shared {
        let repository = match (into, &note.repository) {
            (NoteFilter::Repository(folder), _) => Some(folder),
            (NoteFilter::Global, _) | (NoteFilter::All, None) => None,
            (NoteFilter::All, Some(name)) => match find_repository(name) {
                Some(folder) => Some(folder),
                None => {
                    import.unknown_repositories.insert(name.clone());
                    continue;
                }
            },
        };
        let note = NewNote {
            text: note.text.clone(),
            pattern: WrittenPattern {
                code: note.pattern.clone(),
                files: note.files.clone(),
            },
            repository: repository.cloned(),
        };
        let is_same = |one: &Note| {
            one.text == note.text
                && one.pattern == note.pattern
                && one.repository == note.repository
        };
        if known.iter().any(is_same) || import.new.contains(&note) {
            import.known += 1;
        } else {
            import.new.push(note);
        }
    }
    import
}
