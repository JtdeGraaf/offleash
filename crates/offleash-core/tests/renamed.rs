mod repository;

use std::path::Path;

use offleash_core::arrangement::{ArrangedGroup, Arrangements};
use offleash_core::changes::FileChange;
use offleash_core::commented::{CommentedChanges, CommentedStore};
use offleash_core::comments::{About, CommentPlace, CommentStore, NewComment, Side, WorktreeKey};
use offleash_core::notes::{Check, NotePlace, NoteStore, find_in_changes};
use offleash_core::renamed::follow_renames;
use offleash_core::reviewed::{Progress, ReviewState, ReviewedStore, read_progress, save_progress};
use tempfile::TempDir;

use repository::{run_git, worktree_with_one_commit};

const REVIEWED: Progress = Progress {
    reviewed: 1,
    files: 1,
};

#[test]
fn everything_moves_along_with_a_branch_that_gets_another_name() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    run_git(worktree.path(), &["branch", "first"]);
    save_review_of("first", data.path(), &key);
    run_git(worktree.path(), &["branch", "-m", "first", "second"]);
    run_git(worktree.path(), &["branch", "-m", "second", "third"]);

    follow_renames(data.path(), worktree.path(), &key, "third").unwrap();

    assert_eq!(state_in("third", data.path(), &key), ReviewState::Reviewed);
    assert_eq!(state_in("first", data.path(), &key), ReviewState::ToReview);
    let progress = read_progress(data.path()).unwrap();
    assert_eq!(progress[&(key.clone(), "third".to_owned())].0, REVIEWED);
    let comments = CommentStore::open(data.path()).unwrap().read(&key).unwrap();
    assert_eq!(comments[0].branch.as_deref(), Some("third"));
    let commented = CommentedStore::open(data.path(), key.clone(), Some("third"), "main").unwrap();
    let arrangements = Arrangements::open(data.path()).unwrap();
    assert_eq!(arrangements.read(&key, Some("third")).unwrap(), [group()]);
    assert_eq!(arrangements.read(&key, Some("first")).unwrap(), []);
    assert_eq!(
        commented.read().unwrap(),
        Some(CommentedChanges::new(&[change()]))
    );
}

#[test]
fn a_check_of_the_notes_moves_along_with_the_branch() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    run_git(worktree.path(), &["branch", "first"]);
    let place = |branch: &str| NotePlace::find(worktree.path(), Some(branch.to_owned())).unwrap();
    let mut notes = NoteStore::open(data.path()).unwrap();
    notes.save_check(&place("first"), "main", &[], &[]).unwrap();
    run_git(worktree.path(), &["branch", "-m", "first", "second"]);

    follow_renames(data.path(), worktree.path(), &key, "second").unwrap();

    let check_of = |branch| {
        let found = find_in_changes(&notes, &place(branch), "main", &[]).unwrap();
        found.check
    };
    assert_eq!(check_of("second"), Some(Check::default()));
    assert_eq!(check_of("first"), None);
}

#[test]
fn a_new_branch_with_the_earlier_name_keeps_what_is_its_own() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    run_git(worktree.path(), &["branch", "first"]);
    run_git(worktree.path(), &["branch", "-m", "first", "second"]);
    run_git(worktree.path(), &["branch", "first"]);
    save_review_of("first", data.path(), &key);

    follow_renames(data.path(), worktree.path(), &key, "second").unwrap();

    assert_eq!(state_in("first", data.path(), &key), ReviewState::Reviewed);
    assert_eq!(state_in("second", data.path(), &key), ReviewState::ToReview);
}

/// One reviewed file, with a comment.
fn save_review_of(branch: &str, data: &Path, key: &WorktreeKey) {
    let mut reviewed = ReviewedStore::open(data, key.clone(), Some(branch), "main").unwrap();
    reviewed.mark(&[change()]).unwrap();
    let mut commented = CommentedStore::open(data, key.clone(), Some(branch), "main").unwrap();
    commented.save(&CommentedChanges::new(&[change()])).unwrap();
    save_progress(data, key, Some(branch), REVIEWED).unwrap();
    let mut arrangements = Arrangements::open(data).unwrap();
    arrangements.save(key, Some(branch), &[group()]).unwrap();
    let about = About::Lines(CommentPlace {
        path: "a.txt".to_owned(),
        side: Side::New,
        line: 1,
        lines_above: 0,
        code: "one".to_owned(),
    });
    let comment = NewComment {
        commit: "abc123",
        branch: Some(branch),
        about: &about,
        text: "Why?",
        is_held: false,
    };
    CommentStore::open(data)
        .unwrap()
        .add(key, &comment)
        .unwrap();
}

fn state_in(branch: &str, data: &Path, key: &WorktreeKey) -> ReviewState {
    let store = ReviewedStore::open(data, key.clone(), Some(branch), "main").unwrap();
    store.read().unwrap().state_of(&change())
}

fn group() -> ArrangedGroup {
    ArrangedGroup {
        title: "Login".to_owned(),
        note: None,
        paths: vec!["a.txt".to_owned()],
    }
}

fn change() -> FileChange {
    FileChange {
        path: "a.txt".to_owned(),
        patch: "+++ b/a.txt\n@@ -0,0 +1,1 @@\n+one\n".to_owned(),
        changed_at: None,
        is_generated: false,
    }
}
