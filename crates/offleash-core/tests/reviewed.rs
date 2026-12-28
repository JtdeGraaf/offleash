mod repository;

use offleash_core::changes::FileChange;
use offleash_core::comments::WorktreeKey;
use offleash_core::reviewed::{Progress, ReviewState, ReviewedStore, read_progress, save_progress};
use tempfile::TempDir;

use repository::worktree_with_one_commit;

const PATCH: &str = "+++ b/a.txt\n@@ -1,2 +1,2 @@\n one\n-two\n+three\n";

#[test]
fn a_reviewed_file_comes_back_only_when_its_change_is_different() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let open = || {
        let key = WorktreeKey::find(worktree.path()).unwrap();
        ReviewedStore::open(data.path(), key, None, "main").unwrap()
    };
    let read = || open().read().unwrap();
    assert_eq!(read().state_of(&change(PATCH)), ReviewState::ToReview);

    let other = FileChange {
        path: "b.txt".to_owned(),
        ..change(PATCH)
    };
    open().mark(&[change(PATCH), other.clone()]).unwrap();

    let reviewed = read();
    assert_eq!(reviewed.state_of(&change(PATCH)), ReviewState::Reviewed);
    let moved = PATCH
        .replace("-1,2 +1,2", "-8,2 +9,2")
        .replace(" one", " other");
    assert_eq!(reviewed.state_of(&change(&moved)), ReviewState::Reviewed);
    let edited = PATCH.replace("+three", "+four");
    assert_eq!(
        reviewed.state_of(&change(&edited)),
        ReviewState::ChangedSince
    );

    open().unmark(&[change(PATCH)]).unwrap();
    assert_eq!(read().state_of(&change(PATCH)), ReviewState::ToReview);
    assert_eq!(read().state_of(&other), ReviewState::Reviewed);
}

#[test]
fn what_is_on_screen_is_the_same_as_what_is_saved() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let open = |base: &str| {
        let key = WorktreeKey::find(worktree.path()).unwrap();
        ReviewedStore::open(data.path(), key, Some("step-2"), base).unwrap()
    };
    let changes = [change(PATCH)];
    open("step-1").mark(&changes).unwrap();
    let mut store = open("main");
    let at_first = store.read().unwrap();
    let mut on_screen = at_first.clone();

    let before_mark = on_screen.mark(&changes);
    store.mark(&changes).unwrap();
    let marked = store.read().unwrap();
    assert_eq!(on_screen, marked);

    let before_unmark = on_screen.unmark(&changes);
    store.unmark(&changes).unwrap();
    assert_eq!(on_screen, store.read().unwrap());

    on_screen.put_back(before_unmark);
    assert_eq!(on_screen, marked);
    on_screen.put_back(before_mark);
    assert_eq!(on_screen, at_first);
}

#[test]
fn undoing_a_mark_brings_back_what_was_reviewed_before() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let mut store = ReviewedStore::open(data.path(), key, None, "main").unwrap();
    store.mark(&[change(PATCH)]).unwrap();
    let edited = change(&PATCH.replace("+three", "+four"));
    let mut on_screen = store.read().unwrap();
    let at_first = on_screen.clone();

    let before = on_screen.mark(std::slice::from_ref(&edited));
    store.mark(std::slice::from_ref(&edited)).unwrap();
    let marked = on_screen.clone();
    store.put_back(&before).unwrap();
    let before_undo = on_screen.put_back(before);

    assert_eq!(on_screen, at_first);
    assert_eq!(store.read().unwrap(), at_first);
    assert_eq!(at_first.state_of(&edited), ReviewState::ChangedSince);
    on_screen.put_back(before_undo);
    assert_eq!(on_screen, marked);
}

#[test]
fn the_last_progress_of_each_branch_is_remembered() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let progress = |reviewed| Progress { reviewed, files: 3 };
    let save = |branch, reviewed| {
        save_progress(data.path(), &key, branch, progress(reviewed)).unwrap();
    };
    save(Some("step-1"), 1);
    save(Some("step-1"), 2);
    save(None, 0);

    let saved = read_progress(data.path()).unwrap();

    let of = |branch: &str| saved[&(key.clone(), branch.to_owned())].0;
    assert_eq!((of("step-1"), of("")), (progress(2), progress(0)));
    assert_eq!(saved.len(), 2);
}

#[test]
fn a_file_that_changed_again_shows_only_what_is_new() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let open = || {
        let key = WorktreeKey::find(worktree.path()).unwrap();
        ReviewedStore::open(data.path(), key, None, "main").unwrap()
    };
    let read = || open().read().unwrap();
    let edited = change(&PATCH.replace("+three", "+four"));
    assert_eq!(read().since_review(&edited, 9), None);

    open().mark(&[change(PATCH)]).unwrap();

    assert_eq!(read().since_review(&change(PATCH), 9), None);
    let since = read().since_review(&edited, 9).unwrap();
    assert_eq!(since.changed_lines(), ["-three", "+four"]);
    assert_eq!(since.closest_new_line_of(2), Some(2));
}

#[test]
fn a_file_is_reviewed_for_one_branch_and_base() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let open = |branch: &str, base: &str| {
        let key = WorktreeKey::find(worktree.path()).unwrap();
        ReviewedStore::open(data.path(), key, Some(branch), base).unwrap()
    };

    open("step-2", "step-1").mark(&[change(PATCH)]).unwrap();

    let edited = PATCH.replace("+three", "+four");
    let state = |branch, base, patch| {
        let reviewed = open(branch, base).read().unwrap();
        reviewed.state_of(&change(patch))
    };
    assert_eq!(state("step-2", "step-1", PATCH), ReviewState::Reviewed);
    assert_eq!(state("step-2", "main", &edited), ReviewState::ToReview);
    assert_eq!(state("step-1", "step-1", PATCH), ReviewState::ToReview);
}

#[test]
fn the_same_change_stays_reviewed_with_another_base() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let open = |base: &str| {
        let key = WorktreeKey::find(worktree.path()).unwrap();
        ReviewedStore::open(data.path(), key, Some("step-2"), base).unwrap()
    };
    let state = |base| open(base).read().unwrap().state_of(&change(PATCH));
    open("step-1").mark(&[change(PATCH)]).unwrap();
    assert_eq!(state("main"), ReviewState::Reviewed);

    open("main").unmark(&[change(PATCH)]).unwrap();

    assert_eq!(state("main"), ReviewState::ToReview);
    assert_eq!(state("step-1"), ReviewState::ToReview);
}

#[test]
fn a_binary_file_comes_back_when_its_content_is_different() {
    let binary = |id: &str| change(&format!("index 111..{id}\nBinary files a and b differ\n"));

    assert_eq!(binary("222").fingerprint(), binary("222").fingerprint());
    assert_ne!(binary("222").fingerprint(), binary("333").fingerprint());
}

fn change(patch: &str) -> FileChange {
    FileChange {
        path: "a.txt".to_owned(),
        patch: patch.to_owned(),
        changed_at: None,
        is_generated: false,
    }
}
