use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

use offleash_core::git::{GitError, find_worktree_root, read_changes, read_git};
use tempfile::TempDir;

#[test]
fn read_git_returns_what_git_prints() {
    let worktree = worktree_with_one_commit();
    fs::write(worktree.path().join("new.txt"), "new").unwrap();

    let status = read_git(worktree.path(), &["status", "--porcelain"]).unwrap();

    assert_eq!(status, "?? new.txt\n");
}

#[test]
fn read_git_leaves_the_index_untouched() {
    let worktree = worktree_with_one_commit();
    let index = worktree.path().join(".git/index");
    // A changed file time makes a plain `git status` rewrite the index.
    fs::File::options()
        .write(true)
        .open(worktree.path().join("notes.txt"))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    let index_before = fs::read(&index).unwrap();

    read_git(worktree.path(), &["status"]).unwrap();

    assert_eq!(fs::read(&index).unwrap(), index_before);
}

#[test]
fn read_git_fails_outside_a_repository() {
    let folder = TempDir::new().unwrap();

    let result = read_git(folder.path(), &["status"]);

    assert!(matches!(result, Err(GitError::Failed(_))));
}

#[test]
fn finds_the_top_folder_of_a_worktree() {
    let worktree = worktree_with_one_commit();
    let inner = worktree.path().join("inner");
    fs::create_dir(&inner).unwrap();

    let root = find_worktree_root(&inner).unwrap();

    assert_eq!(
        root.canonicalize().unwrap(),
        worktree.path().canonicalize().unwrap()
    );
}

#[test]
fn read_changes_covers_commits_and_edits_since_the_branch_started() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["branch", "base"]);
    fs::write(folder.join("notes.txt"), "second").unwrap();
    commit(folder);
    fs::write(folder.join("notes.txt"), "third").unwrap();

    let changes = read_changes(folder, "base").unwrap();

    assert_eq!(changed_lines(&changes), ["-first", "+third"]);
}

#[test]
fn read_changes_leaves_out_what_happened_on_the_base_later() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["switch", "--quiet", "--create", "base"]);
    fs::write(folder.join("notes.txt"), "on the base").unwrap();
    commit(folder);
    run_git(folder, &["switch", "--quiet", "-"]);

    assert_eq!(read_changes(folder, "base").unwrap(), "");
}

#[test]
fn read_changes_ignores_the_users_diff_settings() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["config", "diff.noprefix", "true"]);
    run_git(folder, &["config", "color.diff", "always"]);
    fs::write(folder.join("notes.txt"), "second").unwrap();

    let changes = read_changes(folder, "HEAD").unwrap();

    assert!(changes.starts_with("diff --git a/notes.txt b/notes.txt\n"));
    assert_eq!(changed_lines(&changes), ["-first", "+second"]);
}

#[test]
fn read_changes_shows_text_in_an_old_encoding() {
    let worktree = worktree_with_one_commit();
    fs::write(worktree.path().join("notes.txt"), b"caf\xe9").unwrap();

    let changes = read_changes(worktree.path(), "HEAD").unwrap();

    assert_eq!(changed_lines(&changes), ["-first", "+caf\u{fffd}"]);
}

fn changed_lines(patch: &str) -> Vec<&str> {
    patch
        .lines()
        .filter(|line| line.starts_with(['-', '+']))
        .filter(|line| !line.starts_with("---") && !line.starts_with("+++"))
        .collect()
}

fn worktree_with_one_commit() -> TempDir {
    let folder = TempDir::new().unwrap();
    fs::write(folder.path().join("notes.txt"), "first").unwrap();
    run_git(folder.path(), &["init", "--quiet"]);
    commit(folder.path());
    folder
}

fn commit(folder: &Path) {
    run_git(folder, &["add", "notes.txt"]);
    run_git(
        folder,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "--message",
            "change",
        ],
    );
}

fn run_git(folder: &Path, arguments: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .status()
        .unwrap();
    assert!(status.success());
}
