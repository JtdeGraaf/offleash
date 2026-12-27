//! Runs a program that makes a picture of a file.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use std::{fs, io};

use crate::previews::Picture;
use crate::program::{ProgramError, hidden_command, take_answer_within};
use crate::rendering::RenderingError;
use crate::rendering::job::Job;
use crate::rendering::programs::find_first;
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
    ) -> Result<Self, RenderingError> {
        let program = find_first(&settings.programs);
        Ok(Self {
            name,
            program: program.ok_or_else(|| RenderingError::NotInstalled(name.to_owned()))?,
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

    pub fn make_picture(&self, job: &Job) -> Result<Picture, RenderingError> {
        // The one before it.
        let _ = fs::remove_file(&job.picture);
        let said = self.run(&self.settings.arguments, job)?;
        let content = fs::read(&job.picture);
        let content = content.map_err(|_| self.failed(&said))?;
        Ok(Picture {
            format: "png".to_owned(),
            content,
        })
    }

    /// Such as reading a whole project once.
    pub fn prepare(&self, job: &Job) -> Result<(), RenderingError> {
        if !self.settings.prepare.is_empty() {
            self.run(&self.settings.prepare, job)?;
        }
        Ok(())
    }

    /// What the program says.
    fn run(&self, arguments: &[String], job: &Job) -> Result<String, RenderingError> {
        // What an earlier version saved would show up in the picture of the next.
        make_empty(&job.empty_folder).map_err(RenderingError::Folder)?;
        let environment = self.settings.environment.iter();
        let running = hidden_command(&self.program)
            .args(arguments.iter().map(|argument| job.fill_in(argument)))
            .envs(environment.map(|(name, value)| (name, job.fill_in(value))))
            .current_dir(&job.project)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| self.failed(&error.to_string()))?;
        let longest = Duration::from_secs(self.all.longest_seconds);
        match take_answer_within(running, longest) {
            Ok(said) => Ok(String::from_utf8_lossy(&said).into_owned()),
            Err(ProgramError::NoAnswer(seconds)) => {
                Err(RenderingError::TooSlow(self.name.to_owned(), seconds))
            }
            Err(ProgramError::NotStarted(error)) => Err(self.failed(&error.to_string())),
            Err(ProgramError::Failed(reason)) => Err(self.failed(&reason)),
        }
    }

    /// Programs say a lot. The last error tells why they stopped, and otherwise the last line.
    fn failed(&self, said: &str) -> RenderingError {
        let mut lines = said.lines().rev().filter(|line| !line.trim().is_empty());
        let last = lines.clone().next();
        let error = lines.find(|line| line.to_lowercase().contains("error"));
        let reason = error.or(last).unwrap_or_default().trim().to_owned();
        RenderingError::Failed(self.name.to_owned(), reason)
    }
}

fn make_empty(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => fs::create_dir(folder),
    }
}
