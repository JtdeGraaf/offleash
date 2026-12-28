mod repository;

use std::fs;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use offleash_core::settings::SettingsFile;
use offleash_core::watch::{EditedPaths, WatchEvent, WorktreeWatch, watch_worktree};
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

const LONG_ENOUGH: Duration = Duration::from_secs(10);
const SILENCE: Duration = Duration::from_millis(2500);
/// A slow PC can take a while between two edits of one burst.
const QUIET_MILLISECONDS: u64 = 1000;

#[test]
fn a_burst_of_edits_is_reported_once() {
    let worktree = worktree_with_one_commit();
    let (_watch, events) = watch(worktree.path());

    for text in ["one", "two", "three"] {
        fs::write(worktree.path().join("notes.txt"), text).unwrap();
    }

    assert_eq!(edited_paths(&events), ["notes.txt"]);
    assert_eq!(events.recv_timeout(SILENCE), Err(RecvTimeoutError::Timeout));
}

#[test]
fn a_merge_reports_what_it_brought_in_and_a_moved_folder() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::create_dir(folder.join("old")).unwrap();
    fs::write(folder.join("old/page.txt"), "page").unwrap();
    commit(folder);
    run_git(folder, &["switch", "--quiet", "--create", "other"]);
    fs::write(folder.join("new.txt"), "new").unwrap();
    commit(folder);
    run_git(folder, &["switch", "--quiet", "main"]);
    let (_watch, events) = watch(folder);

    run_git(folder, &["merge", "--quiet", "other"]);
    assert_eq!(edited_paths(&events), ["new.txt"]);

    fs::rename(folder.join("old"), folder.join("moved")).unwrap();
    assert_eq!(edited_paths(&events), ["moved", "old"]);
}

#[test]
fn ignored_files_are_not_edits() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join(".gitignore"), "build/\n*.log\n").unwrap();
    fs::create_dir(folder.join("build")).unwrap();
    fs::write(folder.join("build/output.txt"), "first").unwrap();
    let (_watch, events) = watch(folder);

    fs::write(folder.join("build/output.txt"), "second").unwrap();
    // This one is new, so it isn't known yet that git ignores it.
    fs::write(folder.join("server.log"), "started").unwrap();

    assert_eq!(events.recv_timeout(SILENCE), Err(RecvTimeoutError::Timeout));
}

#[test]
fn another_commit_or_branch_is_reported_without_files() {
    let repository = worktree_with_one_commit();
    let elsewhere = TempDir::new().unwrap();
    let path = elsewhere.path().join("work");
    let add = ["worktree", "add", "--quiet", "-b", "work"];
    let arguments = [&add[..], &[path.to_str().unwrap()]].concat();
    run_git(repository.path(), &arguments);
    fs::write(path.join("notes.txt"), "second").unwrap();
    let (_watch, events) = watch(&path);

    commit(&path);
    assert_eq!(edited_paths(&events), [""; 0]);

    run_git(&path, &["switch", "--quiet", "--create", "other"]);
    assert_eq!(edited_paths(&events), [""; 0]);

    // The branch it is compared with.
    fs::write(repository.path().join("notes.txt"), "third").unwrap();
    commit(repository.path());
    assert_eq!(edited_paths(&events), [""; 0]);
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

fn edited_paths(events: &Receiver<WatchEvent>) -> Vec<String> {
    match events.recv_timeout(LONG_ENOUGH) {
        Ok(WatchEvent::Edited(EditedPaths::Known(paths))) => paths.into_iter().collect(),
        other => panic!("{other:?}"),
    }
}

fn watch(folder: &Path) -> (WorktreeWatch, Receiver<WatchEvent>) {
    let settings_folder = TempDir::new().unwrap();
    let mut settings = SettingsFile::in_folder(settings_folder.path())
        .read()
        .unwrap();
    settings.watch.quiet_milliseconds = QUIET_MILLISECONDS;
    settings.watch.longest_wait_milliseconds = 5 * QUIET_MILLISECONDS;
    let (sender, events) = channel();
    let watch = watch_worktree(folder.to_owned(), "main", &settings.watch, move |event| {
        let _ = sender.send(event);
    })
    .unwrap();
    (watch, events)
}
