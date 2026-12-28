//! Runs one version of a web app from a copy.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use globset::GlobSet;

use crate::rendering::RenderingError;
use crate::rendering::copies::{Copy, CopyError, Part};
use crate::rendering::programs::find_first;
use crate::rendering::running::{Values, make_command, run};
use crate::rendering::server::{Server, find_free_port};
use crate::rendering::web::browser::BrowserWindow;
use crate::rendering::web::connection::Running;
use crate::settings::{RenderingSettings, WebApp};
use crate::version::Version;

/// What stays the same while an app is looked at.
#[derive(Clone, Copy)]
pub struct Asked<'a> {
    pub root: &'a Path,
    pub app: &'a WebApp,
    pub all: &'a RenderingSettings,
}

/// Its copy stays in the folder, because installing everything again takes long.
pub struct RunningVersion {
    folder: PathBuf,
    /// Null until the first time.
    copy: Option<Copy>,
    pub server: Option<Server>,
    /// In which the user looks at a page outside of Offleash.
    pub window: Option<BrowserWindow>,
    /// The page that the user uses. It can be closed already.
    pub live: Option<Running>,
}

impl RunningVersion {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            copy: None,
            server: None,
            window: None,
            live: None,
        }
    }

    /// Runs the app as it is in this version. There is no server when this version has no such app, or is null.
    pub fn follow(
        &mut self,
        version: Option<&Version>,
        asked: Asked,
    ) -> Result<(), RenderingError> {
        let Some(version) = version else {
            self.server = None;
            return Ok(());
        };
        let web = &asked.all.web;
        let copy = match self.copy.take() {
            Some(copy) => copy,
            None => {
                let copy = Copy::in_used_folder(self.folder.clone(), &web.kept_folders);
                copy.map_err(CopyError::from)?
            }
        };
        let copy = self.copy.insert(copy);
        let everything = Part {
            folder: "",
            leave_out: &GlobSet::empty(),
            largest: asked.all.largest_copy,
        };
        copy.update(asked.root, version, everything)?;
        let app_folder = self.folder.join(&asked.app.folder);
        if !app_folder.is_dir() {
            self.server = None;
            return Ok(());
        }

        let is_installed = self.is_installed(&app_folder, asked.app);
        if !is_installed {
            // It can hold on to the files that are replaced.
            self.server = None;
            self.install(&app_folder, asked)?;
        }
        if !self.server.as_mut().is_some_and(Server::is_running) {
            self.server = Some(self.start(&app_folder, asked)?);
        }
        Ok(())
    }

    fn is_installed(&self, app_folder: &Path, app: &WebApp) -> bool {
        app.install.is_empty()
            || fs::read(self.installed_file())
                .is_ok_and(|installed| installed == what_to_install(app_folder, app))
    }

    fn install(&self, app_folder: &Path, asked: Asked) -> Result<(), RenderingError> {
        let app = asked.app;
        let longest = Duration::from_secs(asked.all.web.longest_install_seconds);
        run_step(
            &app.install,
            app,
            app_folder,
            &Values::new(),
            |name, command| run(name, command, longest),
        )?;
        let installed = what_to_install(app_folder, app);
        fs::write(self.installed_file(), installed).map_err(RenderingError::Folder)
    }

    fn start(&self, app_folder: &Path, asked: Asked) -> Result<Server, RenderingError> {
        let app = asked.app;
        let port = find_free_port().map_err(RenderingError::Folder)?;
        let longest = Duration::from_secs(asked.all.longest_seconds);
        let log = self.folder.with_extension("log");
        let values = vec![("{port}", port.to_string())];
        run_step(&app.start, app, app_folder, &values, |name, command| {
            Server::start(name, command, port, &log, longest)
        })
    }

    /// Beside the copy, because everything in that comes from the repository.
    fn installed_file(&self) -> PathBuf {
        self.folder.with_extension("installed")
    }
}

fn run_step<T>(
    step: &[String],
    app: &WebApp,
    folder: &Path,
    values: &Values,
    run: impl FnOnce(&str, Command) -> Result<T, RenderingError>,
) -> Result<T, RenderingError> {
    let (name, arguments) = step
        .split_first()
        .ok_or_else(|| RenderingError::NotInstalled(String::new()))?;
    let program = find_first(std::slice::from_ref(name));
    let program = program.ok_or_else(|| RenderingError::NotInstalled(name.clone()))?;
    let mut command = make_command(&program, arguments, &app.environment, values);
    command.current_dir(folder);
    run(name, command)
}

/// Is another one when something else has to be installed.
fn what_to_install(app_folder: &Path, app: &WebApp) -> Vec<u8> {
    let mut all = app.install.join("\n").into_bytes();
    for name in &app.install_when_changed {
        all.push(0);
        // An app doesn't need to have all of them.
        all.extend(fs::read(app_folder.join(name)).unwrap_or_default());
    }
    all
}
