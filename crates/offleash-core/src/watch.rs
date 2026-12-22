use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::git::read_git;
use crate::settings::WatchSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchEvent {
    /// Files changed, and the edits paused.
    Edited,
    /// The worktree was deleted. Nothing follows after this.
    Gone,
}

type SharedWatcher = Arc<Mutex<Option<RecommendedWatcher>>>;

/// Watches a worktree until it is dropped.
pub struct WorktreeWatch(SharedWatcher);

impl Drop for WorktreeWatch {
    fn drop(&mut self) {
        stop(&self.0);
    }
}

pub fn watch_worktree(
    root: PathBuf,
    settings: &WatchSettings,
    report: impl Fn(WatchEvent) + Send + 'static,
) -> notify::Result<WorktreeWatch> {
    let (sender, events) = channel();
    let mut watcher = notify::recommended_watcher(sender)?;
    watcher.watch(&root, RecursiveMode::Recursive)?;
    let shared = Arc::new(Mutex::new(Some(watcher)));

    let watching = Watching {
        ignored: read_ignored_folders(&root),
        root,
        events,
        quiet: Duration::from_millis(settings.quiet_milliseconds),
        longest_wait: Duration::from_millis(settings.longest_wait_milliseconds),
        gone_check: Duration::from_millis(settings.gone_check_milliseconds),
    };
    let watcher = shared.clone();
    thread::spawn(move || watching.run(&watcher, report));
    Ok(WorktreeWatch(shared))
}

struct Watching {
    root: PathBuf,
    events: Receiver<notify::Result<Event>>,
    /// Folders git ignores, such as build output, and other repositories inside this one.
    ignored: Vec<PathBuf>,
    quiet: Duration,
    longest_wait: Duration,
    gone_check: Duration,
}

impl Watching {
    fn run(mut self, watcher: &SharedWatcher, report: impl Fn(WatchEvent)) {
        loop {
            let is_edited = match self.events.recv_timeout(self.gone_check) {
                Ok(event) => self.is_edit(&event) && self.wait_for_pause(&event),
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if self.is_gone() {
                // An open watch keeps Windows from finishing the delete.
                stop(watcher);
                report(WatchEvent::Gone);
                return;
            }
            if is_edited {
                self.ignored = read_ignored_folders(&self.root);
                report(WatchEvent::Edited);
            }
        }
    }

    /// False when the watch was stopped in the meantime.
    fn wait_for_pause(&self, first: &notify::Result<Event>) -> bool {
        let start = Instant::now();
        let mut last_edit = start;
        let mut only_deletes = is_delete(first);
        loop {
            let pause_ends = last_edit + self.quiet;
            // Reading a worktree while it is being deleted would get in the way of the delete.
            let end = if only_deletes {
                pause_ends
            } else {
                pause_ends.min(start + self.longest_wait)
            };
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            match self.events.recv_timeout(left) {
                Ok(event) if self.is_edit(&event) => {
                    only_deletes &= is_delete(&event);
                    last_edit = Instant::now();
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return true,
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    fn is_edit(&self, event: &notify::Result<Event>) -> bool {
        match event {
            Ok(event) if matches!(event.kind, EventKind::Access(_)) => false,
            Ok(event) => event.paths.iter().any(|path| self.is_watched(path)),
            // Too many events at once: something changed, only not known what.
            Err(_) => true,
        }
    }

    fn is_watched(&self, path: &Path) -> bool {
        !path.starts_with(self.root.join(".git"))
            && !self.ignored.iter().any(|folder| path.starts_with(folder))
    }

    /// Git's own file goes with the worktree. Without it, git would answer for a repository around it.
    fn is_gone(&self) -> bool {
        !self.root.join(".git").exists()
    }
}

fn is_delete(event: &notify::Result<Event>) -> bool {
    matches!(event, Ok(event) if matches!(event.kind, EventKind::Remove(_)))
}

fn stop(watcher: &SharedWatcher) {
    let stopped = watcher
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    drop(stopped);
}

fn read_ignored_folders(root: &Path) -> Vec<PathBuf> {
    let list = |arguments: &[&str]| {
        // Without the list more events count as edits, which only costs time.
        read_git(root, arguments).unwrap_or_default()
    };
    let ignored = list(&[
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "-z",
    ]);
    let not_added = list(&["ls-files", "--others", "--exclude-standard", "-z"]);
    ignored
        .split_terminator('\0')
        .chain(not_added.split_terminator('\0'))
        .filter_map(|path| path.strip_suffix('/'))
        .map(|path| root.join(path))
        .collect()
}
