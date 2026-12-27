mod repository;

use std::fs;
use std::time::SystemTime;

use offleash_core::change_size::{ChangeSize, ChangeSizes, read_change_size};
use offleash_core::inbox::read_worktrees;
use offleash_core::settings::{Settings, SettingsFile};
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

#[test]
fn the_size_counts_commits_edits_and_new_files_but_nothing_generated() {
    let repository = worktree_with_one_commit();
    let write = |name: &str, content: &str| fs::write(repository.path().join(name), content);
    run_git(repository.path(), &["switch", "--quiet", "-c", "work"]);
    write("cart.txt", "one\ntwo\n").unwrap();
    commit(repository.path());
    write("notes.txt", "second").unwrap();
    write("new.txt", "a\nb\nc").unwrap();
    write("yarn.lock", "x\n").unwrap();
    fs::write(repository.path().join("logo.png"), [0, 1, 2]).unwrap();

    let counted = read_change_size(repository.path(), "main", &default_settings()).unwrap();

    assert_eq!(counted, size(4, 6, 1));
}

#[test]
fn a_size_is_only_counted_again_after_a_change() {
    let repository = worktree_with_one_commit();
    let settings = default_settings();
    fs::write(repository.path().join("new.txt"), "a\n").unwrap();
    let mut worktree = read_worktrees(repository.path(), &settings)
        .unwrap()
        .remove(0);
    let first = ChangeSizes::read(&[&worktree], &ChangeSizes::default(), &settings);
    fs::write(repository.path().join("other.txt"), "b\n").unwrap();

    let same = ChangeSizes::read(&[&worktree], &first, &settings);
    worktree.last_change = Some(SystemTime::now());
    let later = ChangeSizes::read(&[&worktree], &same, &settings);

    assert_eq!(same.of(&worktree), Some(size(1, 1, 0)));
    assert_eq!(later.of(&worktree), Some(size(2, 2, 0)));
}

fn size(files: usize, added: usize, removed: usize) -> ChangeSize {
    ChangeSize {
        files,
        added,
        removed,
    }
}

fn default_settings() -> Settings {
    let folder = TempDir::new().unwrap();
    SettingsFile::in_folder(folder.path()).read().unwrap()
}
