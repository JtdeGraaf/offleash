//! Runs a program that makes a picture of a file.

use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{fs, io};

use crate::platform::out_of_sight;
use crate::previews::Picture;
use crate::rendering::RenderingError;
use crate::rendering::job::Job;
use crate::running::RunningError;
use crate::running::copies::{Copy, Part};
use crate::running::programs::{find_all, find_first, find_fitting};
use crate::running::versions::{UsedVersion, choose_program};
use crate::running::{failed, fill_in, make_command as fill_command, run};
use crate::settings::{CopiedPart, RendererSettings, RenderingSettings};
use crate::version::Version;

/// One of the programs in the settings, for one picture or more.
pub struct Renderer<'a> {
    pub name: &'a str,
    /// At least one.
    programs: Vec<PathBuf>,
    pub settings: &'a RendererSettings,
    pub all: &'a RenderingSettings,
}

/// From the top of the repository.
pub struct Folders {
    pub copied: String,
    /// Where the program starts. It is in the copied one.
    pub project: String,
}

impl<'a> Renderer<'a> {
    /// All versions that are on this PC, or only the first one when any version will do.
    pub fn find(
        name: &'a str,
        settings: &'a RendererSettings,
        all: &'a RenderingSettings,
    ) -> Result<Self, RunningError> {
        let programs = match &settings.versions {
            Some(_) => find_all(&settings.programs),
            None => find_first(&settings.programs).into_iter().collect(),
        };
        if programs.is_empty() {
            return Err(RunningError::NotInstalled(name.to_owned()));
        }
        Ok(Self {
            name,
            programs,
            settings,
            all,
        })
    }

    /// True when something is not as it was in the copy.
    pub fn update_copy(
        &self,
        copy: &mut Copy,
        root: &Path,
        version: &Version,
        folders: &Folders,
    ) -> Result<bool, RenderingError> {
        let part = Part {
            folder: &folders.copied,
            leave_out: &self.settings.leave_out,
            largest: self.all.largest_copy,
        };
        Ok(copy.update(root, version, part)?)
    }

    /// With the version of the program that the project in the copy needs.
    pub fn make_job(
        &self,
        copy: &Copy,
        folders: &Folders,
        path: &str,
        work: &Path,
    ) -> Result<(Job, Option<UsedVersion>), RunningError> {
        let project = copy.folder().join(&folders.project);
        let versions = self.settings.versions.as_ref();
        let chosen = choose_program(self.name, &self.programs, versions, &project)?;
        let file = copy.folder().join(path);
        let job = Job::new(chosen.program, work, &project, &file, self.all);
        Ok((job, chosen.version))
    }

    /// Files often need others, such as a texture.
    pub fn find_folders(
        &self,
        root: &Path,
        version: &Version,
        path: &str,
    ) -> Result<Folders, RenderingError> {
        let as_text = |folder: &Path| folder.to_string_lossy().replace('\\', "/");
        let mut folders = Path::new(path).ancestors().skip(1);
        let (copied, project) = match &self.settings.copies {
            CopiedPart::Repository => (String::new(), String::new()),
            CopiedPart::Folder => {
                let folder = folders.next().map(as_text).unwrap_or_default();
                (folder.clone(), folder)
            }
            CopiedPart::RepositoryWithProject(name) => {
                let is_project = |folder: &&Path| {
                    let file = folder.join(name);
                    version.has_file(root, &as_text(&file))
                };
                let found = folders.find(is_project).map(as_text);
                let project = found.ok_or_else(|| RenderingError::NoProject(name.clone()))?;
                (String::new(), project)
            }
        };
        Ok(Folders { copied, project })
    }

    pub fn make_picture(&self, job: &Job) -> Result<Picture, RunningError> {
        // The one before it.
        let _ = fs::remove_file(&job.picture);
        let said = self.run(&self.settings.arguments, job)?;
        let content = fs::read(&job.picture);
        let content = content.map_err(|_| failed(self.name, &said))?;
        Ok(Picture {
            format: "png".to_owned(),
            content,
        })
    }

    /// Such as reading a whole project once.
    pub fn prepare(&self, job: &Job) -> Result<(), RunningError> {
        if !self.settings.prepare.is_empty() {
            let prepared = self.run(&self.settings.prepare, job);
            prepared.map_err(|error| self.explain(error, job))?;
        }
        Ok(())
    }

    /// With the reason that the program wrote down, when it did.
    pub fn explain(&self, error: RunningError, job: &Job) -> RunningError {
        let (RunningError::Failed(..), Some(files)) = (&error, &self.settings.errors_in) else {
            return error;
        };
        let files = find_fitting(&fill_in(files, &job.values)).into_iter();
        let mut said = files.filter_map(|file| fs::read_to_string(file).ok());
        let Some(said) = said.find(|said| !said.trim().is_empty()) else {
            return error;
        };
        // The first mistake often causes the others.
        let is_error = |line: &&str| line.to_lowercase().starts_with("error");
        let reason = said.lines().find(is_error).unwrap_or(&said);
        // Where the copy is tells the user nothing. Programs write it with either kind of slash.
        let project: PathBuf = job.project.components().collect();
        let own = format!("{}{MAIN_SEPARATOR}", project.display());
        let reason = reason
            .replace(&own, "")
            .replace(&own.replace(MAIN_SEPARATOR, "/"), "");
        failed(self.name, &reason)
    }

    pub fn make_command(&self, arguments: &[String], job: &Job) -> Result<Command, RunningError> {
        // What an earlier version saved would show up in the picture of the next.
        make_empty(&job.empty_folder).map_err(RunningError::Folder)?;
        let environment = &self.settings.environment;
        let mut command = fill_command(&job.program, arguments, environment, &job.values);
        command.current_dir(&job.project);
        Ok(command)
    }

    pub fn keep_out_of_sight(&self, command: Command) -> Result<Command, RunningError> {
        if !self.settings.opens_window {
            return Ok(command);
        }
        out_of_sight(command).map_err(|error| failed(self.name, &error.to_string()))
    }

    /// What the program says.
    fn run(&self, arguments: &[String], job: &Job) -> Result<String, RunningError> {
        let command = self.make_command(arguments, job)?;
        let longest = Duration::from_secs(self.all.longest_seconds);
        run(self.name, self.keep_out_of_sight(command)?, longest)
    }
}

fn make_empty(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => fs::create_dir(folder),
    }
}
