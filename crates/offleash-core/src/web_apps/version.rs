//! Runs one version of a web app from a copy.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use globset::GlobSet;

use crate::comments::Side;
use crate::running::RunningError;
use crate::running::copies::{Copy, CopyError, Part};
use crate::running::programs::find_first;
use crate::running::progress::{Log, Step, Working};
use crate::running::server::{Server, find_free_port};
use crate::running::{Values, failed, make_command, run_and_log};
use crate::settings::{Limits, WebApp, WebSettings, make_file_patterns};
use crate::version::Version;
use crate::web_apps::browser::BrowserWindow;
use crate::web_apps::connection::Running;

/// What stays the same while an app is looked at.
#[derive(Clone, Copy)]
pub struct Asked<'a> {
    pub root: &'a Path,
    pub app: &'a WebApp,
    pub web: &'a WebSettings,
    pub limits: Limits,
    pub working: &'a Working,
}

/// Its copy stays in the folder, because installing everything again takes long.
pub struct RunningVersion {
    pub side: Side,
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
    pub fn new(side: Side, folder: PathBuf) -> Self {
        Self {
            side,
            folder,
            copy: None,
            server: None,
            window: None,
            live: None,
        }
    }

    /// Runs the app as it is in this version. There is no server when this version has no such app, or is null.
    pub fn follow(&mut self, version: Option<&Version>, asked: Asked) -> Result<(), RunningError> {
        let followed = self.follow_steps(version, asked);
        if followed.is_err() {
            asked.working.fail(self.side);
        }
        followed
    }

    pub fn start_step(&self, step: Step, asked: Asked) -> Result<(), RunningError> {
        asked.working.start(self.side, step, &self.log_file())
    }

    fn follow_steps(
        &mut self,
        version: Option<&Version>,
        asked: Asked,
    ) -> Result<(), RunningError> {
        let Some(version) = version else {
            self.server = None;
            return Ok(());
        };
        self.start_step(Step::Copying, asked)?;
        let web = asked.web;
        let copy = match self.copy.take() {
            Some(copy) => copy,
            None => {
                let kept = web.kept_folders.iter().chain(&asked.app.built_folders);
                let kept: Vec<_> = kept.cloned().collect();
                if asked.app.built_folders.is_empty() {
                    // What was built is not kept.
                    let _ = fs::remove_file(self.built_file());
                }
                let copy = Copy::in_used_folder(self.folder.clone(), &kept);
                copy.map_err(CopyError::from)?
            }
        };
        let copy = self.copy.insert(copy);
        let to_build = make_file_patterns(&asked.app.build_when_changed)
            .map_err(|error| failed("buildWhenChanged", &error.to_string()))?;
        let everything = Part {
            folder: "",
            leave_out: &GlobSet::empty(),
            largest: asked.limits.largest_copy,
        };
        copy.update(asked.root, version, everything)?;
        let built = format!(
            "{}\n{}",
            asked.app.build.join("\n"),
            copy.mark_of(&to_build)
        );
        let app_folder = self.folder.join(&asked.app.folder);
        if !app_folder.is_dir() {
            self.server = None;
            return Ok(());
        }

        if !self.server.as_mut().is_some_and(Server::is_running) {
            Log(&self.log_file())
                .clear()
                .map_err(RunningError::Folder)?;
        }
        let is_installed = self.is_installed(&app_folder, asked.app);
        if !is_installed {
            // It can hold on to the files that are replaced.
            self.server = None;
            self.start_step(Step::Installing, asked)?;
            self.install(&app_folder, asked)?;
        }
        if !(is_installed && self.is_built(&built, asked.app)) && !asked.app.build.is_empty() {
            // One that fails halfway leaves something that fits no code.
            let _ = fs::remove_file(self.built_file());
            self.start_step(Step::Building, asked)?;
            self.build(&app_folder, &built, asked)?;
        }
        if !self.server.as_mut().is_some_and(Server::is_running) {
            self.start_step(Step::Starting, asked)?;
            self.server = Some(self.start(&app_folder, asked)?);
        }
        Ok(())
    }

    fn is_installed(&self, app_folder: &Path, app: &WebApp) -> bool {
        app.install.is_empty()
            || fs::read(self.installed_file())
                .is_ok_and(|installed| installed == what_to_install(app_folder, app))
    }

    fn install(&self, app_folder: &Path, asked: Asked) -> Result<(), RunningError> {
        let app = asked.app;
        let longest = Duration::from_secs(asked.web.longest_install_seconds);
        run_step(
            &app.install,
            app,
            app_folder,
            &Values::new(),
            |name, command| {
                run_and_log(name, command, Log(&self.log_file()), longest, asked.working)
            },
        )?;
        let installed = what_to_install(app_folder, app);
        fs::write(self.installed_file(), installed).map_err(RunningError::Folder)
    }

    fn is_built(&self, built: &str, app: &WebApp) -> bool {
        app.build.is_empty()
            || fs::read_to_string(self.built_file()).is_ok_and(|last| last == built)
    }

    fn build(&self, app_folder: &Path, built: &str, asked: Asked) -> Result<(), RunningError> {
        let app = asked.app;
        let longest = Duration::from_secs(asked.web.longest_install_seconds);
        run_step(
            &app.build,
            app,
            app_folder,
            &Values::new(),
            |name, command| {
                run_and_log(name, command, Log(&self.log_file()), longest, asked.working)
            },
        )?;
        fs::write(self.built_file(), built).map_err(RunningError::Folder)
    }

    fn start(&self, app_folder: &Path, asked: Asked) -> Result<Server, RunningError> {
        let app = asked.app;
        let port = find_free_port().map_err(RunningError::Folder)?;
        let longest = Duration::from_secs(asked.limits.longest_seconds);
        let values = vec![("{port}", port.to_string())];
        run_step(&app.start, app, app_folder, &values, |name, command| {
            let log = self.log_file();
            Server::start(name, command, port, Log(&log), longest, asked.working)
        })
    }

    pub fn log_file(&self) -> PathBuf {
        self.folder.with_extension("log")
    }

    /// What was built, and of which files.
    fn built_file(&self) -> PathBuf {
        self.folder.with_extension("built")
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
    run: impl FnOnce(&str, Command) -> Result<T, RunningError>,
) -> Result<T, RunningError> {
    let (name, arguments) = step
        .split_first()
        .ok_or_else(|| RunningError::NotInstalled(String::new()))?;
    let program = find_first(std::slice::from_ref(name));
    let program = program.ok_or_else(|| RunningError::NotInstalled(name.clone()))?;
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
