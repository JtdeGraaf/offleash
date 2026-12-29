//! Runs a program that makes a picture of a file.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{fs, io};

use crate::platform::out_of_sight;
use crate::previews::Picture;
use crate::rendering::RenderingError;
use crate::rendering::job::Job;
use crate::running::RunningError;
use crate::running::programs::find_first;
use crate::running::{failed, make_command as fill_command, run};
use crate::settings::{CopiedPart, RendererSettings, RenderingSettings};
use crate::version::Version;

/// One of the programs in the settings, for one picture or more.
pub struct Renderer<'a> {
    pub name: &'a str,
    program: PathBuf,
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
    /// The first one that is on this PC.
    pub fn find(
        name: &'a str,
        settings: &'a RendererSettings,
        all: &'a RenderingSettings,
    ) -> Result<Self, RunningError> {
        let program = find_first(&settings.programs);
        Ok(Self {
            name,
            program: program.ok_or_else(|| RunningError::NotInstalled(name.to_owned()))?,
            settings,
            all,
        })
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
            self.run(&self.settings.prepare, job)?;
        }
        Ok(())
    }

    pub fn make_command(&self, arguments: &[String], job: &Job) -> Result<Command, RunningError> {
        // What an earlier version saved would show up in the picture of the next.
        make_empty(&job.empty_folder).map_err(RunningError::Folder)?;
        let environment = &self.settings.environment;
        let mut command = fill_command(&self.program, arguments, environment, &job.values);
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
