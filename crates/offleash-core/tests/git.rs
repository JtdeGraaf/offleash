mod repository;

use std::fs;
use std::time::{Duration, SystemTime};

use offleash_core::git::{GitError, find_worktree_root, read_git};
use tempfile::TempDir;

use repository::worktree_with_one_commit;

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
    read_git(worktree.path(), &["diff", "HEAD"]).unwrap();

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
