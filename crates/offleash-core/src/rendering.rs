//! Pictures of files, made by other programs on this PC. They only get a copy, because many write next to what they open.
//!
//! A renderer is only data: a program and what to ask it, under `rendering` in the settings.

pub mod desktop;
mod job;
pub mod live;
mod renderer;

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{env, fs};

use include_dir::{Dir, include_dir};
use tempfile::TempDir;
use thiserror::Error;

use crate::changes::FileChange;
use crate::previews::{Picture, Rendered};
use crate::rendering::renderer::Renderer;
use crate::running::copies::Copy;
use crate::running::progress::Sides;
use crate::running::versions::UsedVersion;
use crate::running::{RunningError, delete_after_stop};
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
    Rendered(Box<RenderedFile>),
    /// Nothing was opened, because the user has to decide first.
    NeedsTrust(Trust),
    /// No program is set for this file.
    NoRenderer,
}

/// At least one picture.
pub struct RenderedFile {
    pub pictures: Rendered,
    pub versions: UsedVersions,
    /// Why there is no picture of a version, while the other one has one.
    pub problems: Sides<Option<RenderingError>>,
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
    folder: Option<WorkFolder>,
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
            Some(start) => self.render_one(code.root, &start, &change.old_path(), &renderer),
            None => Ok(None),
        };
        let now = self.render_one(code.root, code.version, &change.path, &renderer);
        // Without any picture, the reason is all there is to tell.
        let (before, now) = match (before, now) {
            (Err(_) | Ok(None), Err(error)) | (Err(error), Ok(None)) => return Err(error),
            sides => sides,
        };
        let split = |made: Result<Option<Made>, _>| match made {
            Ok(made) => {
                let (picture, version) = made.map(|made| (made.picture, made.version)).unzip();
                (picture, version.flatten(), None)
            }
            Err(error) => (None, None, Some(error)),
        };
        let (before, before_version, before_problem) = split(before);
        let (now, now_version, now_problem) = split(now);
        Ok(Answer::Rendered(Box::new(RenderedFile {
            pictures: Rendered { before, now },
            versions: Sides {
                before: before_version,
                now: now_version,
            },
            problems: Sides {
                before: before_problem,
                now: now_problem,
            },
        })))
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
            project: folders.project.clone(),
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
        made.needs_preparing |= renderer.update_copy(&mut made.copy, root, version, &folders)?;
        let (job, used) = renderer.make_job(&made.copy, &folders, path, &work)?;
        if made.needs_preparing {
            renderer.prepare(&job)?;
            made.needs_preparing = false;
        }
        let made = Made {
            picture: renderer.make_picture(&job)?,
            version: used,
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
        let folder = WorkFolder::new()?;
        let extracted = SCRIPTS.extract(folder.path());
        extracted.map_err(RunningError::Folder)?;
        Ok(self.folder.insert(folder).path().to_owned())
    }
}

/// Deleted when this is gone. The programs that use it have to be stopped by then.
struct WorkFolder(TempDir);

impl WorkFolder {
    fn new() -> Result<Self, RunningError> {
        delete_left_behind(&env::temp_dir(), SystemTime::now());
        let folder = TempDir::with_prefix(FOLDER_START);
        folder.map(Self).map_err(RunningError::Folder)
    }

    fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        // What stays behind is deleted after a while.
        let _ = delete_after_stop(|| match fs::remove_dir_all(self.path()) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            deleted => deleted,
        });
    }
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
