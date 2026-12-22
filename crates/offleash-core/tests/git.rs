use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

use offleash_core::git::{GitError, read_git};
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

fn worktree_with_one_commit() -> TempDir {
    let folder = TempDir::new().unwrap();
    fs::write(folder.path().join("notes.txt"), "first").unwrap();
    run_git(folder.path(), &["init", "--quiet"]);
    run_git(folder.path(), &["add", "notes.txt"]);
    run_git(
        folder.path(),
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
            "first",
        ],
    );
    folder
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
