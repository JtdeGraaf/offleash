//! Pictures of files, made by other programs on this PC. They only get a copy, because many write next to what they open.
//!
//! A renderer is only data: a program and what to ask it, under `rendering` in the settings.

pub mod copies;
mod job;
mod programs;
mod renderer;

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use include_dir::{Dir, include_dir};
use tempfile::TempDir;
use thiserror::Error;

use crate::changes::FileChange;
use crate::git::GitError;
use crate::previews::Picture;
use crate::rendering::copies::{Copy, CopyError, Part};
use crate::rendering::job::Job;
use crate::rendering::renderer::Renderer;
use crate::settings::{RendererSettings, RenderingSettings};
use crate::trust::{Trust, TrustError, find_trust};
use crate::version::{Compared, Version};

/// What some programs need to know how to make a picture.
static SCRIPTS: Dir = include_dir!("$CARGO_MANIFEST_DIR/renderers");

#[derive(Debug, Error)]
pub enum RenderingError {
    #[error(transparent)]
    Trust(#[from] TrustError),
    #[error("{0} was not found on this PC")]
    NotInstalled(String),
    #[error("there is no {0} in a folder above the file")]
    NoProject(String),
    #[error(transparent)]
    Copy(#[from] CopyError),
    #[error("the folder for the pictures could not be made: {0}")]
    Folder(#[source] io::Error),
    #[error("{0} failed: {1}")]
    Failed(String, String),
    #[error("{0} was not ready after {1} seconds")]
    TooSlow(String, u64),
}

impl From<GitError> for RenderingError {
    fn from(error: GitError) -> Self {
        Self::Copy(error.into())
    }
}

/// What a changed file looks like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// Null for a new file.
    pub before: Option<Picture>,
    /// Null for a deleted file.
    pub now: Option<Picture>,
}

impl Rendered {
    pub fn looks_the_same(&self) -> bool {
        self.before == self.now
    }
}

pub enum Answer {
    Rendered(Rendered),
    /// Nothing was opened, because the user has to decide first.
    NeedsTrust(Trust),
    /// No program is set for this file.
    NoRenderer,
}

/// The name and settings of the program that can make a picture of a file.
pub fn find_renderer<'a>(
    path: &str,
    settings: &'a RenderingSettings,
) -> Option<(&'a str, &'a RendererSettings)> {
    let mut renderers = settings.renderers.iter();
    let found = renderers.find(|(_, one)| one.is_on && one.files.is_match(path))?;
    Some((found.0, found.1))
}

/// Copies and pictures of one review. They are deleted together with this.
#[derive(Default)]
pub struct Renderings {
    /// Null until the first picture.
    folder: Option<TempDir>,
    copies: HashMap<Place, MadeCopy>,
    /// What is in git never changes.
    pictures: HashMap<(Place, String), Picture>,
}

/// What a copy is of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Place {
    renderer: String,
    /// Null for the files on disk.
    commit: Option<String>,
    folder: String,
}

struct MadeCopy {
    copy: Copy,
    /// Stays so when preparing it failed.
    needs_preparing: bool,
}

impl Renderings {
    /// `allowed` is what the user said yes to for this review.
    pub fn render(
        &mut self,
        code: Compared,
        data_folder: &Path,
        change: &FileChange,
        settings: &RenderingSettings,
        allowed: Option<Trust>,
    ) -> Result<Answer, RenderingError> {
        let Some((name, own_settings)) = find_renderer(&change.path, settings) else {
            return Ok(Answer::NoRenderer);
        };
        // Each time, because others can add work to it while it is open.
        let trust = find_trust(code, data_folder, &settings.trusted_repositories)?;
        if trust != Trust::Given && allowed != Some(trust) {
            return Ok(Answer::NeedsTrust(trust));
        }
        let renderer = Renderer::find(name, own_settings, settings)?;
        let start = code.find_start()?.map(|commit| Version::Branch {
            name: code.base.to_owned(),
            commit,
        });
        let before = match start {
            Some(start) => self.render_one(code.root, &start, &change.old_path(), &renderer)?,
            None => None,
        };
        let now = self.render_one(code.root, code.version, &change.path, &renderer)?;
        Ok(Answer::Rendered(Rendered { before, now }))
    }

    /// Null when the file is not in this version.
    fn render_one(
        &mut self,
        root: &Path,
        version: &Version,
        path: &str,
        renderer: &Renderer,
    ) -> Result<Option<Picture>, RenderingError> {
        if !version.has_file(root, path) {
            return Ok(None);
        }
        let place = Place {
            renderer: renderer.name.to_owned(),
            commit: version.branch().map(|_| version.tip().to_owned()),
            folder: renderer.find_folder(root, version, path)?,
        };
        let key = (place.clone(), path.to_owned());
        if let Some(known) = self.pictures.get(&key) {
            return Ok(Some(known.clone()));
        }

        let work = self.make_folder()?;
        let folder = work.join(self.copies.len().to_string());
        let made = self.copies.entry(place.clone());
        let made = made.or_insert_with(|| MadeCopy {
            copy: Copy::new(folder),
            needs_preparing: false,
        });
        let part = Part {
            folder: &place.folder,
            leave_out: &renderer.settings.leave_out,
            largest: renderer.all.largest_copy,
        };
        made.needs_preparing |= made.copy.update(root, version, part)?;
        let project = made.copy.folder().join(&place.folder);
        let file = made.copy.folder().join(path);
        let job = Job::new(&work, &project, &file, renderer.all);
        if made.needs_preparing {
            renderer.prepare(&job)?;
            made.needs_preparing = false;
        }
        let picture = renderer.make_picture(&job)?;
        if place.commit.is_some() {
            self.pictures.insert(key, picture.clone());
        }
        Ok(Some(picture))
    }

    fn make_folder(&mut self) -> Result<PathBuf, RenderingError> {
        if let Some(folder) = &self.folder {
            return Ok(folder.path().to_owned());
        }
        let make = || -> io::Result<TempDir> {
            let folder = TempDir::with_prefix("offleash-")?;
            SCRIPTS.extract(folder.path())?;
            Ok(folder)
        };
        let folder = self.folder.insert(make().map_err(RenderingError::Folder)?);
        Ok(folder.path().to_owned())
    }
}
