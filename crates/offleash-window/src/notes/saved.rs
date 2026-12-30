//! Reads and changes the notes for the changes of one review, away from the thread that draws the window.

use std::path::PathBuf;

use offleash_core::changes::FileChange;
use offleash_core::comments::Comment;
use offleash_core::database::DatabaseError;
use offleash_core::look::Source;
use offleash_core::notes::{
    CommentedCode, Finder, NotePlace, NoteStore, NotesInChanges, find_commented_code,
    find_in_changes,
};
use offleash_core::version::Version;

use crate::error_text::ErrorText as _;

pub(super) struct SavedNotes {
    data_folder: PathBuf,
    root: PathBuf,
    version: Version,
    branch: Option<String>,
    changes: Vec<FileChange>,
    /// Null until the first time.
    opened: Option<(NoteStore, NotePlace)>,
    /// Null until they were read.
    known_version: Option<i64>,
}

/// What there is to know about a comment before the user remembers it.
pub(super) struct LookedAt {
    pub(super) commented: Option<CommentedCode>,
    /// The first note that already finds this code.
    pub(super) same: Option<i64>,
    /// The one that the comment is in.
    pub(super) repository: String,
}

impl SavedNotes {
    pub(super) fn new(source: &Source, changes: &[FileChange]) -> Self {
        Self {
            data_folder: source.data_folder.to_path_buf(),
            root: source.root.clone(),
            version: source.version.clone(),
            branch: source.branch.clone(),
            changes: changes.to_vec(),
            opened: None,
            known_version: None,
        }
    }

    fn open(&mut self) -> Result<&mut (NoteStore, NotePlace), String> {
        if self.opened.is_none() {
            let place = NotePlace::find(&self.root, self.branch.clone());
            let place = place.map_err(|error| error.text())?;
            let store = NoteStore::open(&self.data_folder).map_err(|error| error.text())?;
            self.opened = Some((store, place));
        }
        Ok(self.opened.as_mut().expect("it was just opened"))
    }

    pub(super) fn follow_code(&mut self, changes: Vec<FileChange>) {
        self.changes = changes;
        self.known_version = None;
    }

    /// Null when nothing is different. After a mistake it reads everything again.
    pub(super) fn read_changed(&mut self) -> Result<Option<NotesInChanges>, String> {
        let known_version = self.known_version.take();
        let (store, _) = self.open()?;
        let version = store.version().map_err(|error| error.text())?;
        let changed = if known_version == Some(version) {
            None
        } else {
            Some(self.read()?)
        };
        self.known_version = Some(version);
        Ok(changed)
    }

    fn read(&mut self) -> Result<NotesInChanges, String> {
        self.open()?;
        let (store, place) = self.opened.as_ref().expect("it was just opened");
        find_in_changes(store, place, &self.changes).map_err(|error| error.text())
    }

    /// With everything as it is after it. `change` gets the repository too.
    pub(super) fn change(
        &mut self,
        change: impl FnOnce(&mut NoteStore, &str) -> Result<(), DatabaseError>,
    ) -> Result<NotesInChanges, String> {
        let (store, place) = self.open()?;
        change(store, &place.repository).map_err(|error| error.text())?;
        self.read()
    }

    pub(super) fn look_at(&mut self, comment: &Comment) -> Result<LookedAt, String> {
        self.open()?;
        let (store, place) = self.opened.as_ref().expect("it was just opened");
        let commented = find_commented_code(store, &self.root, &self.version, comment);
        let commented = commented.map_err(|error| error.text())?;
        let notes = store.read_for(&place.repository);
        let notes = notes.map_err(|error| error.text())?;
        let same = commented.as_ref().and_then(|code| {
            // Without a line, a note about the same files says nothing.
            let has_lines = !code.lines.is_empty();
            let mut notes = notes.iter().filter(|_| has_lines);
            let same = notes.find(|note| {
                Finder::new(&note.pattern).is_ok_and(|finder| finder.finds_commented(code))
            });
            same.map(|note| note.id)
        });
        Ok(LookedAt {
            commented,
            same,
            repository: place.repository.clone(),
        })
    }
}
