mod repository;

use std::fs;

use offleash_core::commits::{CommitTitles, read_commit_titles};
use offleash_core::version::Version;

use repository::{commit_with_message, run_git, worktree_with_one_commit};

#[test]
fn the_titles_of_the_latest_commits_are_read_in_the_order_they_were_made() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["switch", "--quiet", "--create", "work"]);
    for title in ["one", "two\n\nWith more to say", "three"] {
        fs::write(folder.join("notes.txt"), title).unwrap();
        commit_with_message(folder, title);
    }

    let read = |most| read_commit_titles(folder, &Version::Worktree, "main", most).unwrap();

    assert_eq!(read(2), titles(&["two", "three"], 1));
    assert_eq!(read(3), titles(&["one", "two", "three"], 0));
}

fn titles(latest: &[&str], earlier: usize) -> CommitTitles {
    CommitTitles {
        latest: latest.iter().map(|title| (*title).to_owned()).collect(),
        earlier,
    }
}
