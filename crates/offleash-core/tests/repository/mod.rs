#![allow(dead_code)] // Each test file uses some of these.

//! Real repositories to test with.

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use tempfile::TempDir;

pub fn worktree_with_one_commit() -> TempDir {
    let folder = TempDir::new().unwrap();
    fs::write(folder.path().join("notes.txt"), "first").unwrap();
    run_git(folder.path(), &["init", "--quiet", "--initial-branch=main"]);
    commit(folder.path());
    folder
}

pub fn commit(folder: &Path) {
    commit_with_message(folder, "change");
}

pub fn commit_with_message(folder: &Path, message: &str) {
    run_git(folder, &["add", "--all"]);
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
            message,
        ],
    );
}

pub fn run_git(folder: &Path, arguments: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .status()
        .unwrap();
    assert!(status.success());
}

/// What git answers, on one line.
pub fn run_git_with_input(folder: &Path, arguments: &[&str], input: impl AsRef<[u8]>) -> String {
    let mut git = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    git.stdin.take().unwrap().write_all(input.as_ref()).unwrap();
    let output = git.wait_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}
