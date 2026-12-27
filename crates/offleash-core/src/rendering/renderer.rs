//! Runs a program that makes a picture of a file.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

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

    /// What to copy, from the top of the repository. Files often need others, such as a texture.
    pub fn find_folder(
        &self,
        root: &Path,
        version: &Version,
        path: &str,
    ) -> Result<String, RenderingError> {
        let mut folders = Path::new(path).ancestors().skip(1);
        let found = match &self.settings.copies {
            CopiedPart::Repository => Some(Path::new("")),
            CopiedPart::Folder => folders.next(),
            CopiedPart::ProjectWith(name) => {
                let is_project = |folder: &&Path| {
                    let file = folder.join(name);
                    version.has_file(root, &file.to_string_lossy().replace('\\', "/"))
                };
                let found = folders.find(is_project);
                Some(found.ok_or_else(|| RenderingError::NoProject(name.clone()))?)
            }
        };
        let folder = found.unwrap_or(Path::new("")).to_string_lossy();
        Ok(folder.replace('\\', "/"))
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
        let running = hidden_command(&self.program)
            .args(arguments.iter().map(|argument| job.fill_in(argument)))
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

    /// Programs say a lot, and why they stopped comes last.
    fn failed(&self, said: &str) -> RenderingError {
        let mut lines = said.lines().rev();
        let reason = lines.find(|line| !line.trim().is_empty());
        let reason = reason.unwrap_or_default().trim().to_owned();
        RenderingError::Failed(self.name.to_owned(), reason)
    }
}
