mod repository;

use std::fs;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use offleash_core::settings::SettingsFile;
use offleash_core::watch::{WatchEvent, WorktreeWatch, watch_worktree};
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

const LONG_ENOUGH: Duration = Duration::from_secs(10);
const SILENCE: Duration = Duration::from_millis(1500);

#[test]
fn a_burst_of_edits_is_reported_once() {
    let worktree = worktree_with_one_commit();
    let (_watch, events) = watch(worktree.path());

    for text in ["one", "two", "three"] {
        fs::write(worktree.path().join("notes.txt"), text).unwrap();
    }

    assert_eq!(events.recv_timeout(LONG_ENOUGH), Ok(WatchEvent::Edited));
    assert!(events.recv_timeout(SILENCE).is_err());
}

#[test]
fn ignored_files_and_commits_are_not_edits() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join(".gitignore"), "build/\n").unwrap();
    fs::create_dir(folder.join("build")).unwrap();
    fs::write(folder.join("build/output.txt"), "first").unwrap();
    let (_watch, events) = watch(folder);

    fs::write(folder.join("build/output.txt"), "second").unwrap();
    commit(folder);

    assert!(events.recv_timeout(SILENCE).is_err());
}

#[test]
fn git_can_remove_a_watched_worktree_and_watching_stops() {
    let repository = worktree_with_one_commit();
    let elsewhere = TempDir::new().unwrap();
    let path = elsewhere.path().join("work");
    let shown_path = path.to_str().unwrap();
    run_git(
        repository.path(),
        &["worktree", "add", "--quiet", shown_path],
    );
    let (_watch, events) = watch(&path);

    run_git(repository.path(), &["worktree", "remove", shown_path]);

    assert_eq!(events.recv_timeout(LONG_ENOUGH), Ok(WatchEvent::Gone));
    assert!(events.recv_timeout(LONG_ENOUGH).is_err());
    assert!(!path.exists());
}

fn watch(folder: &Path) -> (WorktreeWatch, Receiver<WatchEvent>) {
    let settings_folder = TempDir::new().unwrap();
    let settings = SettingsFile::in_folder(settings_folder.path())
        .read()
        .unwrap();
    let (sender, events) = channel();
    let watch = watch_worktree(folder.to_owned(), &settings.watch, move |event| {
        let _ = sender.send(event);
    })
    .unwrap();
    (watch, events)
}
