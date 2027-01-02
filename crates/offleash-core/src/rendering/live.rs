//! Opens a file in both versions for the user to try, such as a scene of a game.

use std::fs::{File, TryLockError};
use std::mem::replace;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use std::{fs, io};

use crate::changes::FileChange;
use crate::comments::Side;
use crate::live_programs::{LiveProgram, Moment, Start, Step, step_together};
use crate::rendering::renderer::Renderer;
use crate::rendering::{RenderingError, SCRIPTS, UsedVersions, WorkFolder, find_renderer};
use crate::running::copies::Copy;
use crate::running::progress::{Log, Sides, Step as Doing, Working};
use crate::running::versions::UsedVersion;
use crate::running::{RunningError, fill_in, run_and_log};
use crate::settings::{LiveSettings, RendererSettings, RenderingSettings};
use crate::trust::{Trust, find_missing_trust};
use crate::version::{Compared, Version};

/// Its time tells when the copies beside it were used last.
const IN_USE: &str = "in-use";
const LONGEST_CLOSE: Duration = Duration::from_secs(5);
const TIME_BETWEEN_TRIES: Duration = Duration::from_millis(50);

pub enum LiveAnswer {
    Opened(Box<LiveFile>),
    /// No program is set to try this file with.
    NoRenderer,
    /// Nothing was opened, because the user has to decide first.
    NeedsTrust(Trust),
}

/// What has to be done before both versions are open.
pub fn steps_to_open(renderer: &RendererSettings) -> Vec<Doing> {
    let builds = !renderer.prepare.is_empty();
    let steps = [
        Some(Doing::Copying),
        builds.then_some(Doing::Building),
        Some(Doing::Starting),
    ];
    steps.into_iter().flatten().collect()
}

/// Both versions of a file, each in a program of its own. They stop when this is gone, and their copies are deleted.
pub struct LiveFile {
    versions: Sides<LiveVersion>,
    logs: Logs,
    used: UsedVersions,
    time_for_step: Duration,
    /// When the next step starts, so a game is not faster than it should be.
    next_step: Instant,
    /// The last one, because the programs hold on to their files.
    copies: Copies,
}

/// What the programs opened. Opening a file again goes faster with them, because only what changed is built.
pub struct Copies {
    folder: CopiesFolder,
    versions: Sides<KeptCopy>,
}

/// Where the copies are.
enum CopiesFolder {
    Temporary(WorkFolder),
    /// It stays, because building everything again takes long. The open file tells others that it is in use.
    Kept(PathBuf, #[expect(dead_code, reason = "only held")] File),
}

impl CopiesFolder {
    fn path(&self) -> &Path {
        match self {
            Self::Temporary(folder) => folder.path(),
            Self::Kept(folder, _) => folder,
        }
    }
}

pub(super) struct KeptCopy {
    pub copy: Copy,
    /// The program that built it. Null while it has to be built.
    pub built_with: Option<PathBuf>,
    /// The files that something was added to, as they were. Null for one that was not there.
    added_to: Vec<(PathBuf, Option<Vec<u8>>)>,
}

impl Copies {
    fn new() -> Result<Self, RunningError> {
        let folder = WorkFolder::new()?;
        let copy_of = |side| KeptCopy {
            copy: Copy::new(folder.path().join(folder_name(side)).join("code")),
            built_with: None,
            added_to: Vec::new(),
        };
        let versions = Sides {
            before: copy_of(Side::Old),
            now: copy_of(Side::New),
        };
        let folder = CopiesFolder::Temporary(folder);
        Ok(Self { folder, versions })
    }

    /// In a folder that an earlier review can have used. In the copies, folders with a name from `kept` stay.
    pub(super) fn in_kept_folder(folder: PathBuf, kept: &[String]) -> Result<Self, RunningError> {
        let open = || {
            fs::create_dir_all(&folder)?;
            let mut options = File::options();
            options.create(true).truncate(false).write(true);
            options.open(folder.join(IN_USE))
        };
        let in_use = open().map_err(RunningError::Folder)?;
        // One that the user just closed still has to stop.
        let started = Instant::now();
        loop {
            match in_use.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if started.elapsed() < LONGEST_CLOSE => {
                    thread::sleep(TIME_BETWEEN_TRIES);
                }
                Err(TryLockError::WouldBlock) => return Err(RunningError::InUse),
                Err(TryLockError::Error(error)) => return Err(RunningError::Folder(error)),
            }
        }
        in_use
            .set_modified(SystemTime::now())
            .map_err(RunningError::Folder)?;
        let copy_of = |side| {
            let copy = Copy::in_used_folder(folder.join(folder_name(side)).join("code"), kept);
            copy.map(|copy| KeptCopy {
                copy,
                built_with: None,
                added_to: Vec::new(),
            })
        };
        let versions = Sides {
            before: copy_of(Side::Old).map_err(RunningError::Folder)?,
            now: copy_of(Side::New).map_err(RunningError::Folder)?,
        };
        let folder = CopiesFolder::Kept(folder, in_use);
        Ok(Self { folder, versions })
    }

    pub(super) fn are_in(&self, folder: &Path) -> bool {
        self.folder.path() == folder
    }

    /// Opens both at the same time. Null for a version without it. `open` gets the folder that is only for this version.
    pub(super) fn open_both<T: Send>(
        &mut self,
        open: impl Fn(Side, PathBuf, &mut KeptCopy) -> Option<T> + Sync,
    ) -> Sides<Option<T>> {
        let folder = self.folder.path();
        let open = |side, kept: &mut KeptCopy| open(side, folder.join(folder_name(side)), kept);
        let Sides { before, now } = &mut self.versions;
        let (before, now) = thread::scope(|scope| {
            let before = scope.spawn(|| open(Side::Old, before));
            let now = open(Side::New, now);
            (before.join().expect("opening never panics"), now)
        });
        Sides { before, now }
    }
}

/// What was built takes a lot of room, so it goes when nobody tried that program for a while. Nothing waits for it.
pub(super) fn delete_unused_copies(folder: PathBuf, longest_days: u64) {
    let longest = Duration::from_secs(longest_days * 24 * 60 * 60);
    thread::spawn(move || {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if is_unused(&entry.path(), SystemTime::now(), longest) {
                // The next time is early enough when something still uses it.
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    });
}

fn is_unused(copies: &Path, now: SystemTime, longest: Duration) -> bool {
    let in_use = File::options().write(true).open(copies.join(IN_USE));
    if in_use.as_ref().is_ok_and(|file| file.try_lock().is_err()) {
        return false;
    }
    // Without that file, deleting it stopped halfway.
    let about = in_use.map_or_else(|_| fs::metadata(copies), |file| file.metadata());
    let used_at = about.and_then(|about| about.modified());
    used_at.is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > longest))
}

impl KeptCopy {
    /// Without what was added to it, or it would be added twice.
    fn clean(&mut self) -> io::Result<()> {
        while let Some((file, before)) = self.added_to.last() {
            match before {
                Some(before) => fs::write(file, before)?,
                None => fs::remove_file(file)?,
            }
            self.added_to.pop();
        }
        Ok(())
    }

    /// The project can have such a file of its own, which still counts.
    fn add(&mut self, file: PathBuf, from: &Path) -> io::Result<()> {
        let added = fs::read(from)?;
        let before = match fs::read(&file) {
            Ok(before) => Some(before),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let all = [before.as_deref().unwrap_or_default(), b"\n", &added].concat();
        self.added_to.push((file.clone(), before));
        fs::write(file, all)
    }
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
    /// One version can fail while the other one works. `allowed` is what the user said yes to for this review. `kept` is
    /// from the last time this same file was open.
    pub fn open(
        code: Compared,
        data_folder: &Path,
        change: &FileChange,
        settings: &RenderingSettings,
        allowed: Option<Trust>,
        kept: Option<Copies>,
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
        let mut copies = kept.map_or_else(Copies::new, Ok)?;
        let (start, old_path) = (code.find_before()?, change.old_path());
        let opened = copies.open_both(|side, work, kept| {
            let (version, path) = match side {
                Side::Old => (start.as_ref()?, old_path.as_ref()),
                Side::New => (code.version, change.path.as_str()),
            };
            if !version.has_file(code.root, path) {
                return None;
            }
            let opening = Opening {
                root: code.root,
                version,
                path,
                side,
                renderer: &renderer,
                live,
                work,
                working,
            };
            Some((log_in(&opening.work), opening.open(kept)))
        });
        working.check()?;
        let (speed, lines) = (live.steps_per_second, live.shown_log_lines);
        let opened = Self::new(opened, copies, speed, lines);
        Ok(LiveAnswer::Opened(Box::new(opened)))
    }

    /// Each version comes with its log.
    pub(super) fn new(
        opened: Sides<Option<(PathBuf, Result<Opened, RenderingError>)>>,
        copies: Copies,
        steps_per_second: NonZeroU32,
        shown_log_lines: usize,
    ) -> Self {
        let Sides { before, now } = opened;
        let (before_log, before) = before.unzip();
        let (now_log, now) = now.unzip();
        let used = |opened: &Option<Result<Opened, _>>| {
            let opened = opened.as_ref()?.as_ref().ok()?;
            opened.version.clone()
        };
        Self {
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
                most_lines: shown_log_lines,
            },
            time_for_step: Duration::from_secs(1) / steps_per_second.get(),
            next_step: Instant::now(),
            copies,
        }
    }

    /// Stops both, and keeps what they opened for the next time.
    pub fn close(self) -> Copies {
        drop(self.versions);
        self.copies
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

pub(super) fn log_in(work: &Path) -> PathBuf {
    work.join("said.log")
}

fn folder_name(side: Side) -> &'static str {
    match side {
        Side::Old => "before",
        Side::New => "now",
    }
}

pub(super) struct Opened {
    pub program: LiveProgram,
    /// Null when it doesn't matter, or nothing tells it.
    pub version: Option<UsedVersion>,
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
    fn open(&self, kept: &mut KeptCopy) -> Result<Opened, RenderingError> {
        let opened = self.go_through_steps(kept);
        if opened.is_err() {
            self.working.fail(self.side);
        }
        opened
    }

    fn go_through_steps(&self, kept: &mut KeptCopy) -> Result<Opened, RenderingError> {
        let (renderer, log) = (self.renderer, log_in(&self.work));
        let extracted = fs::create_dir_all(&self.work).and_then(|()| SCRIPTS.extract(&self.work));
        extracted.map_err(RunningError::Folder)?;
        // What was said the last time is no longer about this.
        let _ = fs::remove_file(&log);
        self.working.start(self.side, Doing::Copying, &log)?;
        kept.clean().map_err(RunningError::Folder)?;
        let folders = renderer.find_folders(self.root, self.version, self.path)?;
        let updated = renderer.update_copy(&mut kept.copy, self.root, self.version, &folders);
        // Also when it stopped halfway.
        if !matches!(updated, Ok(false)) {
            kept.built_with = None;
        }
        updated?;
        let (mut job, used) = renderer.make_job(&kept.copy, &folders, self.path, &self.work)?;
        let steps_per_second = self.live.steps_per_second.to_string();
        job.values.push(("{stepsPerSecond}", steps_per_second));

        let longest = Duration::from_secs(renderer.all.longest_seconds);
        let is_built = kept.built_with.as_ref() == Some(&job.program);
        if !is_built && !renderer.settings.prepare.is_empty() {
            self.working.start(self.side, Doing::Building, &log)?;
            let command = renderer.make_command(&renderer.settings.prepare, &job)?;
            let command = renderer.keep_out_of_sight(command)?;
            let built = run_and_log(renderer.name, command, Log(&log), longest, self.working);
            built.map_err(|error| renderer.explain(error, &job))?;
            kept.built_with = Some(job.program.clone());
        }
        self.working.start(self.side, Doing::Starting, &log)?;
        for added in &self.live.added_files {
            let from = PathBuf::from(fill_in(&added.from, &job.values));
            let file = job.project.join(&added.to);
            kept.add(file, &from).map_err(RunningError::Folder)?;
        }
        let start = Start {
            name: renderer.name.to_owned(),
            command: renderer.make_command(&self.live.arguments, &job)?,
            opens_window: renderer.settings.opens_window,
            uses_windows: false,
            log,
            longest_start: longest,
            longest_step: Duration::from_secs(self.live.longest_step_seconds),
        };
        Ok(Opened {
            program: LiveProgram::start(start, self.working)?,
            version: used,
        })
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn copies_are_only_deleted_when_nobody_used_them_for_a_while() {
        let folder = TempDir::new().unwrap();
        let (place, day) = (folder.path().join("copies"), Duration::from_secs(86400));
        let later = SystemTime::now() + 2 * day;
        let copies = Copies::in_kept_folder(place.clone(), &[]).unwrap();

        assert!(!is_unused(&place, later, day), "they are in use");
        drop(copies);

        assert!(!is_unused(&place, SystemTime::now(), day));
        assert!(is_unused(&place, later, day));
    }
}
