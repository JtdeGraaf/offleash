mod repository;

use std::time::Duration;

use offleash_core::changes::FileChange;
use offleash_core::comments::WorktreeKey;
use offleash_core::renamed::follow_renames;
use offleash_core::summary::{Summaries, TooLong, check_summary};
use tempfile::TempDir;

use repository::{run_git, worktree_with_one_commit};

#[test]
fn every_branch_has_its_own_summary() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let mut summaries = Summaries::open(data.path()).unwrap();
    for (branch, text) in [
        (Some("first"), "Old"),
        (Some("first"), "One"),
        (Some("second"), "Two"),
        (None, "Three"),
        (None, "Four"),
    ] {
        summaries.save(&key, branch, text).unwrap();
    }
    summaries.save(&key, Some("second"), "").unwrap();

    let read = |branch| {
        let summary = summaries.read(&key, branch).unwrap();
        summary.map(|summary| summary.text)
    };

    assert_eq!(read(Some("first")).as_deref(), Some("One"));
    assert_eq!(read(Some("second")), None);
    assert_eq!(read(None).as_deref(), Some("Four"));
}

#[test]
fn a_summary_moves_along_with_a_branch_that_gets_another_name() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let mut summaries = Summaries::open(data.path()).unwrap();
    run_git(worktree.path(), &["branch", "first"]);
    summaries.save(&key, Some("first"), "One").unwrap();
    run_git(worktree.path(), &["branch", "-m", "first", "second"]);

    follow_renames(data.path(), worktree.path(), &key, "second").unwrap();

    let summary = summaries.read(&key, Some("second")).unwrap().unwrap();
    assert_eq!(summary.text, "One");
}

#[test]
fn a_summary_tells_how_many_files_changed_after_it() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let mut summaries = Summaries::open(data.path()).unwrap();
    summaries.save(&key, None, "One").unwrap();
    let summary = summaries.read(&key, None).unwrap().unwrap();

    let second = Duration::from_secs(1);
    let times = [
        Some(summary.written_at - second),
        Some(summary.written_at + second),
        None,
    ];
    let changes = times.map(|changed_at| FileChange {
        path: "a".to_owned(),
        patch: String::new(),
        changed_at,
        is_generated: false,
    });

    assert_eq!(summary.count_newer(&changes), 1);
}

#[test]
fn a_long_summary_is_refused() {
    assert_eq!(check_summary("éé", 2), Ok(()));
    let too_long = TooLong { length: 3, most: 2 };
    assert_eq!(check_summary("ééé", 2), Err(too_long));
}
