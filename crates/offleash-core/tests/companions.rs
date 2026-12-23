mod repository;

use std::fs;
use std::path::Path;

use offleash_core::changes::read_changes;
use offleash_core::companions::{MissingFile, PastChanges};
use offleash_core::settings::SettingsFile;
use offleash_core::version::Version;
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

#[test]
fn names_a_file_that_nearly_always_changes_along() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    for round in 0..5 {
        change(folder, &["Room.java", "Room é.sql", "PROGRESS.md"], round);
    }
    // Door.java changes along in only four of ten commits.
    for round in 0..4 {
        change(
            folder,
            &["Room.java", "Room é.sql", "Door.java"],
            round + 10,
        );
    }
    change(folder, &["Room.java"], 20);
    run_git(folder, &["branch", "base"]);
    fs::write(folder.join("Room.java"), "changed").unwrap();

    assert_eq!(
        find_missing(folder),
        [MissingFile {
            path: "Room é.sql".to_owned(),
            companion: "Room.java".to_owned(),
            times_together: 9,
            times_changed: 10,
        }]
    );

    fs::write(folder.join("Room é.sql"), "changed").unwrap();
    assert_eq!(find_missing(folder), []);
}

#[test]
fn says_nothing_about_files_that_are_gone_or_changed_in_one_big_commit() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    let many: Vec<String> = (0..31).map(|number| format!("{number}.java")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    for round in 0..5 {
        change(folder, &many, round);
        change(folder, &["Room.java", "Gone.java"], round);
    }
    fs::remove_file(folder.join("Gone.java")).unwrap();
    commit(folder);
    run_git(folder, &["branch", "base"]);
    fs::write(folder.join("Room.java"), "changed").unwrap();
    fs::write(folder.join("1.java"), "changed").unwrap();

    assert_eq!(find_missing(folder), []);
}

fn change(folder: &Path, paths: &[&str], round: usize) {
    for path in paths {
        fs::write(folder.join(path), round.to_string()).unwrap();
    }
    commit(folder);
}

fn find_missing(folder: &Path) -> Vec<MissingFile> {
    let settings = SettingsFile::in_folder(TempDir::new().unwrap().path())
        .read()
        .unwrap();
    let changes = read_changes(
        folder,
        &Version::Worktree,
        "base",
        3,
        &settings.generated_files,
    )
    .unwrap();
    let past = PastChanges::read(folder, &Version::Worktree, "base", &settings).unwrap();
    past.find_missing(folder, &Version::Worktree, &changes, &settings.history)
}
