mod repository;

use std::fs;
use std::path::Path;

use offleash_core::comments::{About, CommentStore, NewAnswer, NewComment, WorktreeKey};
use offleash_core::next_review::find_next_review;
use offleash_core::settings::SettingsFile;
use tempfile::TempDir;

use repository::worktree_with_one_commit;

#[test]
fn questions_come_first_then_answers_then_what_is_ready_and_then_it_starts_again() {
    let data = TempDir::new().unwrap();
    let [answered, question, ready, unchanged] = [0; 4].map(|_| worktree_with_one_commit());
    for worktree in [&answered, &question, &ready] {
        fs::write(worktree.path().join("new.txt"), "new").unwrap();
    }
    for worktree in [&answered, &question, &ready, &unchanged] {
        let settings = SettingsFile::in_folder(data.path());
        settings.add_repository(worktree.path()).unwrap();
    }
    let read = answer_comment(data.path(), answered.path(), false);
    answer_comment(data.path(), question.path(), false);
    let decide = answer_comment(data.path(), question.path(), true);

    let next = |current: Option<&TempDir>| {
        let current = current.map(TempDir::path);
        let next = find_next_review(data.path(), current).unwrap()?;
        Some((key_of(&next.worktree.path), next.comment))
    };

    let of = |worktree: &TempDir, comment| Some((key_of(worktree.path()), comment));
    assert_eq!(next(None), of(&question, Some(decide)));
    assert_eq!(next(Some(&question)), of(&answered, Some(read)));
    assert_eq!(next(Some(&answered)), of(&ready, None));
    assert_eq!(next(Some(&ready)), of(&question, Some(decide)));
    assert_eq!(next(Some(&unchanged)), of(&question, Some(decide)));
}

#[test]
fn every_ready_review_has_its_turn_before_a_question_comes_back() {
    let data = TempDir::new().unwrap();
    let [question, first, second] = [0; 3].map(|_| worktree_with_one_commit());
    for worktree in [&question, &first, &second] {
        fs::write(worktree.path().join("new.txt"), "new").unwrap();
        let settings = SettingsFile::in_folder(data.path());
        settings.add_repository(worktree.path()).unwrap();
    }
    answer_comment(data.path(), question.path(), true);

    let mut seen = vec![key_of(question.path())];
    for _ in 0..3 {
        let current = seen.last().unwrap().folder().to_owned();
        let next = find_next_review(data.path(), Some(&current))
            .unwrap()
            .unwrap();
        seen.push(key_of(&next.worktree.path));
    }

    assert_eq!(seen[3], seen[0]);
    let mut others = [&seen[1], &seen[2]].map(|key| key.folder().to_owned());
    others.sort();
    let mut expected = [&first, &second].map(|one| key_of(one.path()).folder().to_owned());
    expected.sort();
    assert_eq!(others, expected);
}

#[test]
fn comments_that_are_not_sent_yet_also_wait_for_the_user() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let comment = NewComment {
        commit: "abc123",
        branch: Some("main"),
        about: &About::Everything,
        text: "Why?",
        is_held: true,
    };
    let store = CommentStore::open(data.path()).unwrap();
    store.add(&key_of(worktree.path()), &comment).unwrap();

    let next = find_next_review(data.path(), None).unwrap().unwrap();

    assert_eq!(key_of(&next.worktree.path), key_of(worktree.path()));
    assert_eq!(next.comment, None);
}

#[test]
fn a_review_is_never_the_next_after_itself() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let settings = SettingsFile::in_folder(data.path());
    settings.add_repository(worktree.path()).unwrap();
    fs::write(worktree.path().join("new.txt"), "new").unwrap();
    let find = |current| find_next_review(data.path(), current).unwrap();
    assert!(find(None).is_some());
    assert_eq!(find(Some(worktree.path())), None);

    answer_comment(data.path(), worktree.path(), true);

    assert_eq!(find(Some(worktree.path())), None);
}

/// Returns its id.
fn answer_comment(data: &Path, worktree: &Path, needs_user: bool) -> i64 {
    let mut store = CommentStore::open(data).unwrap();
    let key = key_of(worktree);
    let comment = NewComment {
        commit: "abc123",
        branch: Some("main"),
        about: &About::Everything,
        text: "Why?",
        is_held: false,
    };
    store.add(&key, &comment).unwrap();
    let id = store.read(&key).unwrap().last().unwrap().id;
    store
        .resolve(&key, id, &NewAnswer::new("Because", needs_user))
        .unwrap();
    id
}

fn key_of(worktree: &Path) -> WorktreeKey {
    WorktreeKey::find(worktree).unwrap()
}
