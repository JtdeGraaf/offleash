//! What a slow job is doing now, so the user can follow it and stop it.

use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::comments::Side;
use crate::platform::open_at_end;
use crate::running::RunningError;

/// In the order in which they happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Copying,
    Installing,
    Building,
    Starting,
    /// The user does this.
    SigningIn,
    TakingPictures,
    Opening,
}

/// Something for each of the two versions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sides<T> {
    pub before: T,
    pub now: T,
}

/// Where one version of an app is.
#[derive(Debug, Clone)]
pub struct Doing {
    pub step: Step,
    /// How long this step takes already.
    pub time: Duration,
    /// What the programs of the user say. It doesn't have to be there yet.
    pub log: PathBuf,
    /// It stopped in this step.
    pub has_failed: bool,
}

/// Where a version is, with what its programs said last.
#[derive(Debug, Clone)]
pub struct Followed {
    pub doing: Doing,
    /// Empty when no program said anything.
    pub said: String,
}

struct StepSoFar {
    step: Step,
    since: Instant,
    log: PathBuf,
    /// Null while it goes on.
    failed_after: Option<Duration>,
}

/// Shared by who works and who looks at it. Each copy is about the same work.
#[derive(Clone, Default)]
pub struct Working(Arc<State>);

#[derive(Default)]
struct State {
    is_cancelled: AtomicBool,
    before: Mutex<Option<StepSoFar>>,
    now: Mutex<Option<StepSoFar>>,
}

impl Working {
    /// Whether someone else is still at work with it, or looks at it.
    pub fn is_shared(&self) -> bool {
        Arc::strong_count(&self.0) > 1
    }

    fn of(&self, side: Side) -> MutexGuard<'_, Option<StepSoFar>> {
        let steps = match side {
            Side::Old => &self.0.before,
            Side::New => &self.0.now,
        };
        steps.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Fails when the user doesn't want it any more.
    pub fn start(&self, side: Side, step: Step, log: &Path) -> Result<(), RunningError> {
        self.check()?;
        *self.of(side) = Some(StepSoFar {
            step,
            since: Instant::now(),
            log: log.to_owned(),
            failed_after: None,
        });
        Ok(())
    }

    pub fn fail(&self, side: Side) {
        if let Some(step) = &mut *self.of(side) {
            step.failed_after = Some(step.since.elapsed());
        }
    }

    /// Null before it starts, and for a version without such an app.
    pub fn step(&self, side: Side) -> Option<Doing> {
        self.of(side).as_ref().map(|step| Doing {
            step: step.step,
            time: step.failed_after.unwrap_or_else(|| step.since.elapsed()),
            log: step.log.clone(),
            has_failed: step.failed_after.is_some(),
        })
    }

    /// How far both versions are, with the last lines of their logs. Null before one starts. `hide` takes out what only the
    /// user may see.
    pub fn look(
        &self,
        most_lines: usize,
        hide: impl Fn(&str) -> String,
    ) -> Sides<Option<Followed>> {
        let look = |side| {
            let doing = self.step(side)?;
            let said = hide(&Log(&doing.log).read_end(most_lines));
            Some(Followed { doing, said })
        };
        Sides {
            before: look(Side::Old),
            now: look(Side::New),
        }
    }

    /// It stops as soon as it can.
    pub fn cancel(&self) {
        self.0.is_cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.is_cancelled.load(Ordering::Relaxed)
    }

    pub fn check(&self) -> Result<(), RunningError> {
        if self.is_cancelled() {
            Err(RunningError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// What all steps of a version say, one after the other.
#[derive(Debug, Clone, Copy)]
pub struct Log<'a>(pub &'a Path);

impl Log<'_> {
    pub fn clear(self) -> io::Result<()> {
        File::create(self.0).map(drop)
    }

    /// Starts with the command. Gives back where its answer starts.
    pub fn start(self, command: &str) -> io::Result<(File, u64)> {
        let mut file = open_at_end(self.0)?;
        writeln!(file, "> {command}")?;
        let start = file.metadata()?.len();
        Ok((file, start))
    }

    /// Empty when there is nothing to read.
    pub fn read_from(self, start: u64) -> String {
        let said = fs::read(self.0).unwrap_or_default();
        let said = said.get(start as usize..).unwrap_or_default();
        String::from_utf8_lossy(said).into_owned()
    }

    /// Without the colours that programs write for a terminal.
    pub fn read_end(self, most_lines: usize) -> String {
        let said = without_colors(&self.read_from(0));
        let lines: Vec<&str> = said.lines().collect();
        lines[lines.len().saturating_sub(most_lines)..].join("\n")
    }
}

fn without_colors(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '\u{1b}' => {
                // It ends with a letter, such as `[32m`.
                letters.find(char::is_ascii_alphabetic);
            }
            // Programs write over the same line to show how far they are.
            '\r' => {}
            _ => shown.push(letter),
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn each_version_has_its_own_step() {
        let working = Working::default();
        let log = Path::new("log");
        working.start(Side::Old, Step::Copying, log).unwrap();
        working.start(Side::New, Step::Copying, log).unwrap();
        working.start(Side::New, Step::Installing, log).unwrap();
        working.fail(Side::New);

        let (before, now) = (working.step(Side::Old), working.step(Side::New));
        let (before, now) = (before.unwrap(), now.unwrap());
        assert_eq!((before.step, before.has_failed), (Step::Copying, false));
        assert_eq!((now.step, now.has_failed), (Step::Installing, true));
    }

    #[test]
    fn nothing_starts_after_the_user_stopped_it() {
        let working = Working::default();
        working.clone().cancel();

        let started = working.start(Side::New, Step::Copying, Path::new("log"));
        assert!(matches!(started, Err(RunningError::Cancelled)));
        assert!(working.step(Side::New).is_none());
    }

    #[test]
    fn a_log_keeps_what_every_step_said() {
        let folder = TempDir::new().unwrap();
        let file = folder.path().join("now.log");
        let log = Log(&file);
        log.clear().unwrap();
        let (mut said, _) = log.start("npm ci").unwrap();
        writeln!(said, "\u{1b}[32madded\u{1b}[0m 3 packages").unwrap();
        let (mut said, start) = log.start("npm start").unwrap();
        writeln!(said, "ready").unwrap();

        assert_eq!(log.read_from(start), "ready\n");
        assert_eq!(log.read_end(3), "added 3 packages\n> npm start\nready");
    }
}
