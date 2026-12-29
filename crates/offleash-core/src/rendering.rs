//! Pictures of files, made by other programs on this PC. They only get a copy, because many write next to what they open.
//!
//! A renderer is only data: a program and what to ask it, under `rendering` in the settings.

mod job;
pub mod live;
mod renderer;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{env, fs};

use include_dir::{Dir, include_dir};
use tempfile::TempDir;
use thiserror::Error;

use crate::changes::FileChange;
use crate::previews::{Picture, Rendered};
use crate::rendering::job::Job;
use crate::rendering::renderer::Renderer;
use crate::running::RunningError;
use crate::running::copies::{Copy, Part};
use crate::running::progress::Sides;
use crate::running::versions::UsedVersion;
use crate::settings::{RendererSettings, RenderingSettings};
use crate::trust::{Trust, find_missing_trust};
use crate::version::{Compared, Version};

/// What some programs need to know how to make a picture.
static SCRIPTS: Dir = include_dir!("$CARGO_MANIFEST_DIR/renderers");

const FOLDER_START: &str = "offleash-pictures-";
/// A review that is open for longer without a new picture is no longer in use.
const LONGEST_KEPT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, Error)]
pub enum RenderingError {
    #[error(transparent)]
    Running(RunningError),
    #[error("there is no {0} in a folder above the file")]
    NoProject(String),
}

/// Everything that can go wrong with a program, such as with the copy it gets.
impl<E: Into<RunningError>> From<E> for RenderingError {
    fn from(error: E) -> Self {
        Self::Running(error.into())
    }
}

/// Which version of the program was used. Null when the project or the program doesn't tell.
pub type UsedVersions = Sides<Option<UsedVersion>>;

pub enum Answer {
    Rendered(Rendered, Box<UsedVersions>),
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
    pictures: HashMap<(Place, String), Made>,
}

/// A picture, and what it was made with.
#[derive(Clone)]
struct Made {
    picture: Picture,
    version: Option<UsedVersion>,
}

/// What a copy is of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Place {
    renderer: String,
    /// Null for the files on disk.
    commit: Option<String>,
    /// Each project has to be prepared.
    project: String,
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
        if let Some(trust) = find_missing_trust(code, data_folder, allowed)? {
            return Ok(Answer::NeedsTrust(trust));
        }
        let renderer = Renderer::find(name, own_settings, settings)?;
        let before = match code.find_before()? {
            Some(start) => self.render_one(code.root, &start, &change.old_path(), &renderer)?,
            None => None,
        };
        let now = self.render_one(code.root, code.version, &change.path, &renderer)?;
        let split = |made: Option<Made>| made.map(|made| (made.picture, made.version)).unzip();
        let ((before, before_version), (now, now_version)) = (split(before), split(now));
        let versions = Sides {
            before: before_version.flatten(),
            now: now_version.flatten(),
        };
        Ok(Answer::Rendered(
            Rendered { before, now },
            Box::new(versions),
        ))
    }

    /// Null when the file is not in this version.
    fn render_one(
        &mut self,
        root: &Path,
        version: &Version,
        path: &str,
        renderer: &Renderer,
    ) -> Result<Option<Made>, RenderingError> {
        if !version.has_file(root, path) {
            return Ok(None);
        }
        let folders = renderer.find_folders(root, version, path)?;
        let place = Place {
            renderer: renderer.name.to_owned(),
            commit: version.branch().map(|_| version.tip().to_owned()),
            project: folders.project,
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
            folder: &folders.copied,
            leave_out: &renderer.settings.leave_out,
            largest: renderer.all.largest_copy,
        };
        made.needs_preparing |= made.copy.update(root, version, part)?;
        let project = made.copy.folder().join(&place.project);
        let file = made.copy.folder().join(path);
        let chosen = renderer.choose_program(&project)?;
        let job = Job::new(chosen.program, &work, &project, &file, renderer.all);
        if made.needs_preparing {
            renderer.prepare(&job)?;
            made.needs_preparing = false;
        }
        let made = Made {
            picture: renderer.make_picture(&job)?,
            version: chosen.version,
        };
        if place.commit.is_some() {
            self.pictures.insert(key, made.clone());
        }
        Ok(Some(made))
    }

    fn make_folder(&mut self) -> Result<PathBuf, RenderingError> {
        if let Some(folder) = &self.folder {
            return Ok(folder.path().to_owned());
        }
        let folder = make_work_folder()?;
        let extracted = SCRIPTS.extract(folder.path());
        extracted.map_err(RunningError::Folder)?;
        Ok(self.folder.insert(folder).path().to_owned())
    }
}

fn make_work_folder() -> Result<TempDir, RunningError> {
    delete_left_behind(&env::temp_dir(), SystemTime::now());
    TempDir::with_prefix(FOLDER_START).map_err(RunningError::Folder)
}

/// Copies stay behind when Offleash was stopped by force.
fn delete_left_behind(folder: &Path, now: SystemTime) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let is_ours = entry
            .file_name()
            .to_string_lossy()
            .starts_with(FOLDER_START);
        let written_at = entry.metadata().and_then(|about| about.modified());
        let age = written_at.map(|at| now.duration_since(at).unwrap_or_default());
        if is_ours && age.is_ok_and(|age| age > LONGEST_KEPT) {
            // The next time is early enough when something still uses it.
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_copies_are_deleted() {
        let folder = TempDir::new().unwrap();
        let (ours, other) = (
            folder.path().join("offleash-pictures-1"),
            folder.path().join("other"),
        );
        fs::create_dir_all(ours.join("0")).unwrap();
        fs::create_dir(&other).unwrap();

        delete_left_behind(folder.path(), SystemTime::now());
        assert!(ours.exists());

        delete_left_behind(folder.path(), SystemTime::now() + 2 * LONGEST_KEPT);
        assert!(!ours.exists());
        assert!(other.exists());
    }
}
