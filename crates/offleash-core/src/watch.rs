use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{
    Config, Event, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher as _,
};

use crate::git::read_git_names;
use crate::platform::with_slashes;
use crate::settings::WatchSettings;
use crate::standing::GitFolder;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    /// Files changed, and the edits paused. Without paths only a commit or a branch did.
    Edited(EditedPaths),
    /// The worktree was deleted. Nothing follows after this.
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditedPaths {
    /// From the root, with slashes. A folder stands for everything in it.
    Known(BTreeSet<String>),
    /// Too much happened at once to know.
    Unknown,
}

impl EditedPaths {
    pub fn and(self, later: Self) -> Self {
        match (self, later) {
            (Self::Known(mut paths), Self::Known(later)) => {
                paths.extend(later);
                Self::Known(paths)
            }
            _ => Self::Unknown,
        }
    }
}

type SharedWatcher = Arc<Mutex<Option<RecommendedWatcher>>>;

/// Stops watching when it is dropped.
pub struct WorktreeWatch(SharedWatcher);

impl Drop for WorktreeWatch {
    fn drop(&mut self) {
        stop(&self.0);
    }
}

/// Also reports when the worktree, or the branch it is compared with, gets another commit.
pub fn watch_worktree(
    root: PathBuf,
    base: &str,
    settings: &WatchSettings,
    report: impl Fn(WatchEvent) + Send + 'static,
) -> notify::Result<WorktreeWatch> {
    let (sender, events) = channel();
    // Linux also tells when a file is only read, and Offleash reads a lot of them.
    let only_edits = Config::default()
        .with_event_kinds(EventKindMask::CORE)
        // A link can lead out of the worktree, such as the packages of pnpm.
        .with_follow_symlinks(false);
    let mut watcher = RecommendedWatcher::new(sender, only_edits)?;
    watcher.watch(&root, RecursiveMode::Recursive)?;
    let shared = Arc::new(Mutex::new(Some(watcher)));

    let watching = Watching {
        ignored: read_ignored(&root),
        git_folder: GitFolder::find(&root),
        base: base.to_owned(),
        root,
        events,
        quiet: Duration::from_millis(settings.quiet_milliseconds),
        longest_wait: Duration::from_millis(settings.longest_wait_milliseconds),
        check_time: Duration::from_millis(settings.check_milliseconds),
    };
    let watcher = shared.clone();
    thread::spawn(move || watching.run(&watcher, report));
    Ok(WorktreeWatch(shared))
}

struct Watching {
    root: PathBuf,
    events: Receiver<notify::Result<Event>>,
    /// What git ignores, such as build output, and other repositories inside this one.
    ignored: HashSet<PathBuf>,
    git_folder: GitFolder,
    base: String,
    quiet: Duration,
    longest_wait: Duration,
    check_time: Duration,
}

impl Watching {
    fn run(mut self, watcher: &SharedWatcher, report: impl Fn(WatchEvent)) {
        let mut standing = self.git_folder.read_standing(&self.base);
        let mut checked_at = Instant::now();
        loop {
            let edited = match self.events.recv_timeout(self.check_time) {
                Ok(event) if self.is_edit(&event) => self.wait_for_pause(event),
                Ok(_) | Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if self.is_gone() {
                // An open watch keeps Windows from finishing the delete.
                stop(watcher);
                report(WatchEvent::Gone);
                return;
            }
            if edited.is_some() {
                self.ignored = read_ignored(&self.root);
            }
            let edited = edited.and_then(|paths| self.leave_out_ignored(paths));
            if edited.is_none() && checked_at.elapsed() < self.check_time {
                continue;
            }
            let standing_before = standing;
            standing = self.git_folder.read_standing(&self.base);
            checked_at = Instant::now();
            if edited.is_some() || standing != standing_before {
                let paths = edited.unwrap_or(EditedPaths::Known(BTreeSet::new()));
                report(WatchEvent::Edited(paths));
            }
        }
    }

    /// Null when the watch was stopped in the meantime.
    fn wait_for_pause(&self, first: notify::Result<Event>) -> Option<EditedPaths> {
        let start = Instant::now();
        let mut last_edit = start;
        let mut only_deletes = is_delete(&first);
        let mut edits = vec![first];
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
                return Some(self.paths_in(&edits));
            }
            match self.events.recv_timeout(left) {
                Ok(event) if self.is_edit(&event) => {
                    only_deletes &= is_delete(&event);
                    last_edit = Instant::now();
                    edits.push(event);
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return Some(self.paths_in(&edits)),
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    fn paths_in(&self, edits: &[notify::Result<Event>]) -> EditedPaths {
        let mut paths = BTreeSet::new();
        for edit in edits {
            let Some(event) = known_event(edit) else {
                return EditedPaths::Unknown;
            };
            // Windows also reports every folder an edited file is in. Only a new or moved one matters.
            let is_moved = matches!(
                event.kind,
                EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))
            );
            let edited = event
                .paths
                .iter()
                .filter(|path| self.is_watched(path) && (is_moved || !path.is_dir()))
                .filter_map(|path| path.strip_prefix(&self.root).ok())
                .map(|path| with_slashes(&path.to_string_lossy()));
            paths.extend(edited.filter(|path| !path.is_empty()));
        }
        EditedPaths::Known(paths)
    }

    /// Null when nothing else was edited. A new file is only known to be ignored after asking git again.
    fn leave_out_ignored(&self, edited: EditedPaths) -> Option<EditedPaths> {
        let EditedPaths::Known(mut paths) = edited else {
            return Some(edited);
        };
        let had_paths = !paths.is_empty();
        paths.retain(|path| self.is_watched(&self.root.join(path)));
        (!had_paths || !paths.is_empty()).then_some(EditedPaths::Known(paths))
    }

    fn is_edit(&self, event: &notify::Result<Event>) -> bool {
        known_event(event).is_none_or(|event| event.paths.iter().any(|path| self.is_watched(path)))
    }

    fn is_watched(&self, path: &Path) -> bool {
        !path.starts_with(self.root.join(".git"))
            && !path.ancestors().any(|path| self.ignored.contains(path))
    }

    /// Git's own file goes with the worktree. Without it, git would answer for a repository around it.
    fn is_gone(&self) -> bool {
        !self.root.join(".git").exists()
    }
}

/// Null when too much happened at once: something changed, only not known what.
fn known_event(event: &notify::Result<Event>) -> Option<&Event> {
    event.as_ref().ok().filter(|event| !event.need_rescan())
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

fn read_ignored(root: &Path) -> HashSet<PathBuf> {
    let list = |arguments: &[&str]| {
        // Without the list more events count as edits, which only costs time.
        read_git_names(root, arguments).unwrap_or_default()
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
    // Another repository is the only folder git names here. The files are new ones.
    let repositories = not_added.iter().filter(|path| path.ends_with('/'));
    ignored
        .iter()
        .chain(repositories)
        .map(|path| root.join(path.trim_end_matches('/')))
        .collect()
}

#[cfg(test)]
mod tests {
    use notify::event::Flag;

    use super::*;

    #[test]
    fn lost_events_count_as_an_unknown_edit() {
        let edit = Event::new(EventKind::Any).add_path("page.txt".into());
        let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);

        assert_eq!(known_event(&Ok(edit.clone())), Some(&edit));
        assert_eq!(known_event(&Ok(lost)), None);
        assert_eq!(known_event(&Err(notify::Error::generic("full"))), None);
    }
}
