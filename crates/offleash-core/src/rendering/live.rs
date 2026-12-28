//! Opens a file in both versions for the user to try, such as a scene of a game.

use std::fs::{self, File};
use std::io::{self, Write as _};
use std::mem::replace;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;

use crate::changes::FileChange;
use crate::comments::Side;
use crate::live_programs::{LiveProgram, Moment, Start, Step, step_together};
use crate::rendering::job::Job;
use crate::rendering::renderer::Renderer;
use crate::rendering::{RenderingError, SCRIPTS, UsedVersions, find_renderer, make_work_folder};
use crate::running::copies::{Copy, Part};
use crate::running::progress::{Log, Sides, Step as Doing, Working};
use crate::running::versions::UsedVersion;
use crate::running::{RunningError, delete_after_stop, fill_in, run_and_log};
use crate::settings::{LiveSettings, RenderingSettings};
use crate::trust::{Trust, find_missing_trust};
use crate::version::{Compared, Version};

pub enum LiveAnswer {
    Opened(Box<LiveFile>),
    /// No program is set to try this file with.
    NoRenderer,
    /// Nothing was opened, because the user has to decide first.
    NeedsTrust(Trust),
}

/// Both versions of a file, each in a program of its own. They stop when this is gone, and their copies are deleted.
pub struct LiveFile {
    versions: Sides<LiveVersion>,
    logs: Logs,
    used: UsedVersions,
    time_for_step: Duration,
    /// When the next step starts, so a game is not faster than it should be.
    next_step: Instant,
    folder: TempDir,
}

enum LiveVersion {
    Running(LiveProgram),
    /// The user has to hear why.
    Failed(RenderingError),
    /// It failed before, or the file is not in this version.
    Gone,
}

/// What each version says. Null for a version without the file.
#[derive(Clone)]
pub struct Logs {
    files: Sides<Option<PathBuf>>,
    most_lines: usize,
}

/// What happened in one version, which can also be why it stopped. Null when it is not there any more.
pub type LiveMoment = Option<Result<Moment, RenderingError>>;

impl LiveFile {
    /// One version can fail while the other one works. `allowed` is what the user said yes to for this review.
    pub fn open(
        code: Compared,
        data_folder: &Path,
        change: &FileChange,
        settings: &RenderingSettings,
        allowed: Option<Trust>,
        working: &Working,
    ) -> Result<LiveAnswer, RenderingError> {
        let found = find_renderer(&change.path, settings);
        let found = found.and_then(|(name, own)| Some((name, own, own.live.as_ref()?)));
        let Some((name, own_settings, live)) = found else {
            return Ok(LiveAnswer::NoRenderer);
        };
        if let Some(trust) = find_missing_trust(code, data_folder, allowed)? {
            return Ok(LiveAnswer::NeedsTrust(trust));
        }
        let renderer = Renderer::find(name, own_settings, settings)?;
        let folder = make_work_folder()?;
        let open = |side, version: Option<&Version>, path: &str| {
            let version = version.filter(|version| version.has_file(code.root, path))?;
            let opening = Opening {
                root: code.root,
                version,
                path,
                side,
                renderer: &renderer,
                live,
                work: folder.path().join(folder_name(side)),
                working,
            };
            Some((opening.log_file(), opening.open()))
        };

        let start = code.find_before()?;
        let old_path = change.old_path();
        let (before, now) = thread::scope(|scope| {
            let before = scope.spawn(|| open(Side::Old, start.as_ref(), &old_path));
            let now = open(Side::New, Some(code.version), &change.path);
            (before.join().expect("opening never panics"), now)
        });
        working.check()?;
        let (before_log, before) = before.unzip();
        let (now_log, now) = now.unzip();
        let used = |opened: &Option<Result<Opened, _>>| {
            let opened = opened.as_ref()?.as_ref().ok()?;
            opened.version.clone()
        };
        let opened = Self {
            used: Sides {
                before: used(&before),
                now: used(&now),
            },
            versions: Sides {
                before: before.into(),
                now: now.into(),
            },
            logs: Logs {
                files: Sides {
                    before: before_log,
                    now: now_log,
                },
                most_lines: live.shown_log_lines,
            },
            time_for_step: Duration::from_secs(1) / live.steps_per_second.max(1),
            next_step: Instant::now(),
            folder,
        };
        Ok(LiveAnswer::Opened(Box::new(opened)))
    }

    pub fn used_versions(&self) -> UsedVersions {
        self.used.clone()
    }

    pub fn logs(&self) -> Logs {
        self.logs.clone()
    }

    /// Apart from the step itself, so what the user does until then is still in it.
    pub fn wait_for_next_step(&self) {
        thread::sleep(self.next_step.saturating_duration_since(Instant::now()));
    }

    /// Both versions do the same.
    pub fn step(&mut self, step: &Step) -> Sides<LiveMoment> {
        // A slow step is not made up for by faster ones after it.
        self.next_step = Instant::now().max(self.next_step + self.time_for_step);
        let Sides { before, now } = &mut self.versions;
        let running = [&mut *before, &mut *now].into_iter();
        let running = running.filter_map(|version| match version {
            LiveVersion::Running(program) => Some(program),
            LiveVersion::Failed(_) | LiveVersion::Gone => None,
        });
        let mut moments = step_together(running, step).into_iter();
        Sides {
            before: before.take_over(&mut moments),
            now: now.take_over(&mut moments),
        }
    }
}

impl Drop for LiveFile {
    fn drop(&mut self) {
        // They hold on to their files.
        self.versions = Sides {
            before: LiveVersion::Gone,
            now: LiveVersion::Gone,
        };
        // What stays behind is deleted after a while.
        let _ = delete_after_stop(|| fs::remove_dir_all(self.folder.path()));
    }
}

impl From<Option<Result<Opened, RenderingError>>> for LiveVersion {
    fn from(opened: Option<Result<Opened, RenderingError>>) -> Self {
        match opened {
            Some(Ok(opened)) => Self::Running(opened.program),
            Some(Err(error)) => Self::Failed(error),
            None => Self::Gone,
        }
    }
}

impl LiveVersion {
    /// Takes the next moment when this version is still running. Why it failed is told once.
    fn take_over(
        &mut self,
        moments: &mut impl Iterator<Item = Result<Moment, RunningError>>,
    ) -> LiveMoment {
        if let Self::Running(_) = self {
            match moments.next()? {
                Ok(moment) => return Some(Ok(moment)),
                Err(error) => *self = Self::Failed(error.into()),
            }
        }
        match replace(self, Self::Gone) {
            Self::Failed(error) => Some(Err(error)),
            Self::Running(_) | Self::Gone => None,
        }
    }
}

impl Logs {
    pub fn read(&self) -> Sides<Option<String>> {
        let read = |file: &Option<PathBuf>| {
            let file = file.as_ref()?;
            Some(Log(file).read_end(self.most_lines))
        };
        Sides {
            before: read(&self.files.before),
            now: read(&self.files.now),
        }
    }
}

fn folder_name(side: Side) -> &'static str {
    match side {
        Side::Old => "before",
        Side::New => "now",
    }
}

struct Opened {
    program: LiveProgram,
    version: Option<UsedVersion>,
}

/// One version that is on its way.
struct Opening<'a> {
    root: &'a Path,
    version: &'a Version,
    path: &'a str,
    side: Side,
    renderer: &'a Renderer<'a>,
    live: &'a LiveSettings,
    /// Only for this version, so both can run at the same time.
    work: PathBuf,
    working: &'a Working,
}

impl Opening<'_> {
    fn log_file(&self) -> PathBuf {
        self.work.join("said.log")
    }

    fn open(&self) -> Result<Opened, RenderingError> {
        let opened = self.go_through_steps();
        if opened.is_err() {
            self.working.fail(self.side);
        }
        opened
    }

    fn go_through_steps(&self) -> Result<Opened, RenderingError> {
        let (renderer, log) = (self.renderer, self.log_file());
        let extracted = fs::create_dir_all(&self.work).and_then(|()| SCRIPTS.extract(&self.work));
        extracted.map_err(RunningError::Folder)?;
        self.working.start(self.side, Doing::Copying, &log)?;
        let folders = renderer.find_folders(self.root, self.version, self.path)?;
        let mut copy = Copy::new(self.work.join("code"));
        let part = Part {
            folder: &folders.copied,
            leave_out: &renderer.settings.leave_out,
            largest: renderer.all.largest_copy,
        };
        copy.update(self.root, self.version, part)?;
        let project = copy.folder().join(&folders.project);
        let file = copy.folder().join(self.path);
        let chosen = renderer.choose_program(&project)?;
        let mut job = Job::new(chosen.program, &self.work, &project, &file, renderer.all);
        let steps_per_second = self.live.steps_per_second.to_string();
        job.values.push(("{stepsPerSecond}", steps_per_second));

        let longest = Duration::from_secs(renderer.all.longest_seconds);
        if !renderer.settings.prepare.is_empty() {
            self.working.start(self.side, Doing::Building, &log)?;
            let command = renderer.make_command(&renderer.settings.prepare, &job)?;
            let command = renderer.keep_out_of_sight(command)?;
            run_and_log(renderer.name, command, Log(&log), longest, self.working)?;
        }
        self.working.start(self.side, Doing::Starting, &log)?;
        for added in &self.live.added_files {
            let from = PathBuf::from(fill_in(&added.from, &job.values));
            add_to(&project.join(&added.to), &from).map_err(RunningError::Folder)?;
        }
        let start = Start {
            name: renderer.name.to_owned(),
            command: renderer.make_command(&self.live.arguments, &job)?,
            opens_window: renderer.settings.opens_window,
            log,
            longest_start: longest,
            longest_step: Duration::from_secs(self.live.longest_step_seconds),
        };
        Ok(Opened {
            program: LiveProgram::start(start, self.working)?,
            version: chosen.version,
        })
    }
}

/// The project can have such a file of its own, which still counts.
fn add_to(file: &Path, from: &Path) -> io::Result<()> {
    let added = fs::read(from)?;
    let mut file = File::options().append(true).create(true).open(file)?;
    file.write_all(b"\n")?;
    file.write_all(&added)
}
