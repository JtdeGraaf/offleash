mod repository;

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use offleash_core::changes::{FileChange, read_changes};
use offleash_core::comments::Side;
use offleash_core::origin::{Commit, LineOrigin, find_line_origin};
use offleash_core::settings::SettingsFile;
use offleash_core::version::Version;
use tempfile::TempDir;

use repository::{commit, commit_with_message, run_git, worktree_with_one_commit};

#[test]
fn a_line_comes_from_the_commit_that_wrote_it() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join("café.txt"), "one\ntwo words\n").unwrap();
    commit_with_message(
        folder,
        "feat: say two\n\nBecause one is not enough.\nReally.",
    );
    fs::write(folder.join("café.txt"), "one\n    two   words\n").unwrap();
    commit(folder);
    run_git(folder, &["branch", "base"]);
    fs::write(folder.join("café.txt"), "one\nthree\nfour\n").unwrap();

    let removed = find(folder, "café.txt", Side::Old, 2);

    let LineOrigin::Committed(history) = removed else {
        panic!("the removed line was committed");
    };
    let found = &history.commits[0];
    let age = SystemTime::now().duration_since(found.written_at).unwrap();
    assert!(age < Duration::from_secs(60));
    assert_eq!(
        *found,
        Commit {
            id: found.id.clone(),
            author: "Test".to_owned(),
            written_at: found.written_at,
            title: "feat: say two".to_owned(),
            explanation: "Because one is not enough.\nReally.".to_owned(),
            other_path: None,
        }
    );
    assert_eq!(
        find(folder, "café.txt", Side::New, 2),
        LineOrigin::NotCommitted
    );
    commit_with_message(folder, "feat: say three");
    assert_eq!(
        title(find(folder, "café.txt", Side::New, 2)),
        "feat: say three"
    );
}

#[test]
fn a_line_in_a_new_file_is_not_committed() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["branch", "base"]);
    fs::write(folder.join("new[1].txt"), "one\n").unwrap();

    assert_eq!(
        find(folder, "new[1].txt", Side::New, 1),
        LineOrigin::NotCommitted
    );
}

#[test]
fn an_old_line_of_a_renamed_file_is_found_under_its_old_name() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join("old name.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
    commit_with_message(folder, "feat: count");
    run_git(folder, &["branch", "base"]);
    run_git(folder, &["mv", "old name.txt", "new name.txt"]);
    fs::write(folder.join("new name.txt"), "one\ntwo\nthree\nfour\n5\n").unwrap();
    commit(folder);

    assert_eq!(
        title(find(folder, "new name.txt", Side::Old, 5)),
        "feat: count"
    );
}

#[test]
fn older_commits_of_a_line_follow_it_through_the_file_up_to_the_most_asked_for() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    let path = folder.join("rooms.txt");
    let titles = || match find(folder, "rooms.txt", Side::Old, 3) {
        LineOrigin::Committed(history) => {
            let titles = history.commits.into_iter().map(|commit| commit.title);
            (titles.collect::<Vec<_>>(), history.has_more)
        }
        LineOrigin::NotCommitted => panic!("the line was committed"),
    };
    fs::write(&path, "kitchen\nhall = 1\n").unwrap();
    commit_with_message(folder, "feat: hall");
    fs::write(&path, "attic\nkitchen\nhall = 1\n").unwrap();
    commit_with_message(folder, "feat: attic");
    fs::write(&path, "attic\nkitchen\nhall = 2\n").unwrap();
    commit_with_message(folder, "fix: hall\n\nIt is wider.");
    run_git(folder, &["branch", "base"]);
    fs::write(&path, "attic\nkitchen\n").unwrap();

    assert_eq!(
        titles(),
        (vec!["fix: hall".to_owned(), "feat: hall".to_owned()], false)
    );

    run_git(folder, &["checkout", "--quiet", "--", "."]);
    fs::write(&path, "attic\nkitchen\nhall = 3\n").unwrap();
    commit_with_message(folder, "fix: hall again");
    run_git(folder, &["branch", "--force", "base"]);
    fs::write(&path, "attic\nkitchen\n").unwrap();

    assert_eq!(
        titles(),
        (
            vec!["fix: hall again".to_owned(), "fix: hall".to_owned()],
            true
        )
    );
}

fn title(origin: LineOrigin) -> String {
    match origin {
        LineOrigin::Committed(history) => history.commits[0].title.clone(),
        LineOrigin::NotCommitted => panic!("the line was committed"),
    }
}

fn find(folder: &Path, path: &str, side: Side, line: usize) -> LineOrigin {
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
    let is_wanted = |change: &&FileChange| change.path == path;
    let change = changes.iter().find(is_wanted).unwrap();
    find_line_origin(folder, &Version::Worktree, "base", change, side, line, 2).unwrap()
}

#[test]
fn a_line_in_an_old_encoding_is_found_without_starting_a_converter() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["config", "diff.old.textconv", "no-such-program"]);
    fs::write(folder.join(".gitattributes"), "*.txt diff=old\n").unwrap();
    fs::write(folder.join("menu.txt"), b"caf\xe9\n").unwrap();
    commit_with_message(folder, "feat: coffee");
    run_git(folder, &["branch", "base"]);
    fs::write(folder.join("menu.txt"), "tea\n").unwrap();

    assert_eq!(
        title(find(folder, "menu.txt", Side::Old, 1)),
        "feat: coffee"
    );
}
