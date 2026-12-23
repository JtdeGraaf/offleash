mod repository;

use std::fs;

use offleash_core::agent::{answer_hook, describe};
use offleash_core::comments::{
    Comment, CommentError, CommentPlace, CommentStore, Exchange, NewComment, Side, WorktreeKey,
};
use offleash_core::database::DatabaseError;
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::TempDir;

use repository::worktree_with_one_commit;

const LONG_ENOUGH: usize = 8000;

#[test]
fn a_comment_is_still_there_after_opening_the_store_again() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    add(&open(&data), &key, "Why?");

    let comment = open(&data).read(&key).unwrap().remove(0);

    assert_eq!((comment.id, comment.commit.as_str()), (1, "abc123"));
    assert_eq!((comment.place, comment.text.as_str()), (place(), "Why?"));
    assert_eq!((comment.sent_at, comment.answer), (None, None));
}

#[test]
fn a_comment_on_another_branch_says_so() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let store = open(&data);
    store
        .add(
            &key,
            &NewComment {
                branch: Some("step-2"),
                ..comment("Why?", &place())
            },
        )
        .unwrap();
    add(&store, &key, "And this?");

    let comments = store.read(&key).unwrap();

    assert_eq!(comments[0].branch.as_deref(), Some("step-2"));
    assert_eq!(comments[1].branch, None);
    let mentions = |checked_out| {
        let text = describe(&comments, checked_out);
        text.matches("in branch step-2").count()
    };
    assert_eq!(mentions(Some("main")), 1);
    assert_eq!(mentions(None), 1);
    assert_eq!(mentions(Some("step-2")), 0);
}

#[test]
fn a_worktree_is_found_from_any_folder_in_it_and_never_from_the_one_around_it() {
    let outer = worktree_with_one_commit();
    let inner = outer.path().join("inner/deep");
    fs::create_dir_all(&inner).unwrap();
    let key = WorktreeKey::find(outer.path());
    assert!(key.is_some());
    assert_eq!(WorktreeKey::find(&inner), key);

    fs::write(outer.path().join("inner/.git"), "gitdir: elsewhere").unwrap();
    assert_ne!(WorktreeKey::find(&inner), key);
}

#[test]
fn an_agent_resolves_a_comment_once_and_only_in_its_own_worktree() {
    let (worktree, other) = (worktree_with_one_commit(), worktree_with_one_commit());
    let data = TempDir::new().unwrap();
    let store = open(&data);
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let other_key = WorktreeKey::find(other.path()).unwrap();
    add(&store, &key, "Rename this");

    let elsewhere = store.resolve(&other_key, 1, "Done");
    assert!(matches!(elsewhere, Err(CommentError::NotFound(1))));
    store.resolve(&key, 1, "Renamed").unwrap();
    assert!(matches!(
        store.resolve(&key, 1, "Again"),
        Err(CommentError::NotFound(1))
    ));

    assert_eq!(store.read_open(&key).unwrap(), []);
    assert_eq!(
        store.read(&key).unwrap()[0].answer.as_deref(),
        Some("Renamed")
    );
}

#[test]
fn a_closed_comment_is_gone_and_a_reply_is_sent_with_what_was_said_before() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let mut store = open(&data);
    let key = WorktreeKey::find(worktree.path()).unwrap();
    add(&store, &key, "first");
    add(&store, &key, "second");
    assert_eq!(store.take_unsent(&key, <[_]>::len).unwrap().len(), 2);

    store.close(1).unwrap();
    store.resolve(&key, 2, "Done").unwrap();
    store.reply(2, "Not like that", false).unwrap();

    let sent_again = store.take_unsent(&key, <[_]>::len).unwrap();
    assert_eq!(texts(&sent_again), ["Not like that"]);
    let earlier = Exchange {
        text: "second".to_owned(),
        answer: "Done".to_owned(),
    };
    assert_eq!(sent_again[0].earlier, [earlier]);
    assert!(describe(&sent_again, None).ends_with(
        "The user said earlier: second\nThe answer was: Done\nThe user says: Not like that\n\n"
    ));
}

#[test]
fn only_an_answered_comment_gets_a_reply() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let mut store = open(&data);
    let key = WorktreeKey::find(worktree.path()).unwrap();
    add(&store, &key, "first");

    let reply = store.reply(1, "More", false);

    assert!(matches!(reply, Err(CommentError::NotFound(1))));
    assert_eq!(texts(&store.read(&key).unwrap()), ["first"]);
}

#[test]
fn an_agent_gets_a_held_comment_only_after_the_user_sends_it() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let mut store = open(&data);
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let place = place();
    for text in ["first", "second"] {
        let held = NewComment {
            is_held: true,
            ..comment(text, &place)
        };
        store.add(&key, &held).unwrap();
    }

    assert_eq!(store.read_open(&key).unwrap(), []);
    assert_eq!(store.take_unsent(&key, <[_]>::len).unwrap(), []);
    let counts = store.count_by_worktree().unwrap()[&key];
    assert_eq!((counts.held, counts.waiting), (2, 0));

    store.send_held(&key).unwrap();

    let sent = store.take_unsent(&key, <[_]>::len).unwrap();
    assert_eq!(texts(&sent), ["first", "second"]);
}

#[test]
fn a_comment_on_several_lines_says_which() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let store = open(&data);
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let place = CommentPlace {
        lines_above: 2,
        ..place()
    };
    store.add(&key, &comment("Shorter", &place)).unwrap();

    let comments = store.read(&key).unwrap();

    assert_eq!(comments[0].place, place);
    assert!(describe(&comments, None).starts_with("Comment 1 on src/Page.java:10-12\n"));
}

#[test]
fn closing_a_comment_can_be_undone() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let store = open(&data);
    let key = WorktreeKey::find(worktree.path()).unwrap();
    add(&store, &key, "Why?");
    store.resolve(&key, 1, "Because").unwrap();
    let before = store.read(&key).unwrap();

    store.close(1).unwrap();
    assert_eq!(store.read(&key).unwrap(), []);
    store.undo_close(1).unwrap();

    assert_eq!(store.read(&key).unwrap(), before);
}

#[test]
fn a_closed_comment_keeps_its_answer_in_the_history_but_no_longer_counts() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let store = open(&data);
    let key = WorktreeKey::find(worktree.path()).unwrap();
    for text in ["closed", "answered", "waiting"] {
        add(&store, &key, text);
    }
    store.resolve(&key, 1, "Done").unwrap();
    store.close(1).unwrap();
    store.resolve(&key, 2, "Also done").unwrap();

    let history = store.read_all(&key).unwrap();

    assert_eq!(texts(&history), ["closed", "answered", "waiting"]);
    assert_eq!(history[0].answer.as_deref(), Some("Done"));
    assert!(history[0].is_closed && history[0].handled_at.is_some());
    let counts = store.count_by_worktree().unwrap()[&key];
    assert_eq!((counts.waiting, counts.answered), (1, 1));
}

#[test]
fn the_version_changes_when_someone_else_saves() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let store = open(&data);
    let before = store.version().unwrap();
    assert_eq!(store.version().unwrap(), before);

    add(&open(&data), &key, "From outside");

    assert_ne!(store.version().unwrap(), before);
}

#[test]
fn nothing_is_saved_when_a_newer_offleash_changed_the_database() {
    let (repository, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let worktree = WorktreeKey::find(repository.path()).unwrap();
    let store = open(&data);
    let newer = Connection::open(data.path().join("offleash.db")).unwrap();
    newer.pragma_update(None, "user_version", 1000).unwrap();

    let saved = store.add(&worktree, &comment("Why?", &place()));

    assert!(matches!(
        saved,
        Err(CommentError::Database(DatabaseError::TooNew))
    ));
}

#[test]
fn a_hook_gets_each_comment_once() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let mut store = open(&data);
    let key = WorktreeKey::find(worktree.path()).unwrap();
    add(&store, &key, "Use the clock");
    let input = json!({ "cwd": worktree.path(), "hook_event_name": "Stop", "session_id": "1" });

    let answer = answer_hook(&input.to_string(), &mut store, LONG_ENOUGH).unwrap();
    let answer: Value = serde_json::from_str(&answer.unwrap()).unwrap();

    assert_eq!(answer["hookSpecificOutput"]["hookEventName"], "Stop");
    let text = answer["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(text.ends_with(
        "Comment 1 on src/Page.java:12\nCode: save();\nThe user says: Use the clock\n\n"
    ));
    assert_eq!(
        answer_hook(&input.to_string(), &mut store, LONG_ENOUGH).unwrap(),
        None
    );
}

#[test]
fn a_hook_leaves_comments_for_the_main_conversation() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let mut store = open(&data);
    let key = WorktreeKey::find(worktree.path()).unwrap();
    add(&store, &key, "Not for a subagent");
    let input =
        json!({ "cwd": worktree.path(), "hook_event_name": "PostToolBatch", "agent_id": "a" });

    assert_eq!(
        answer_hook(&input.to_string(), &mut store, LONG_ENOUGH).unwrap(),
        None
    );
    assert_eq!(store.read(&key).unwrap()[0].sent_at, None);
}

#[test]
fn comments_that_do_not_fit_wait_for_the_next_hook() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let mut store = open(&data);
    let key = WorktreeKey::find(worktree.path()).unwrap();
    add(&store, &key, &"long ".repeat(1000));
    add(&store, &key, &"longer ".repeat(1000));
    let input = json!({ "cwd": worktree.path(), "hook_event_name": "Stop" }).to_string();

    let first = answer_hook(&input, &mut store, LONG_ENOUGH)
        .unwrap()
        .unwrap();
    assert!(first.contains("Comment 1 ") && !first.contains("Comment 2 "));
    let second = answer_hook(&input, &mut store, LONG_ENOUGH)
        .unwrap()
        .unwrap();
    assert!(second.contains("Comment 2 "));
}

fn open(data: &TempDir) -> CommentStore {
    CommentStore::open(data.path()).unwrap()
}

fn add(store: &CommentStore, worktree: &WorktreeKey, text: &str) {
    store.add(worktree, &comment(text, &place())).unwrap();
}

fn comment<'a>(text: &'a str, place: &'a CommentPlace) -> NewComment<'a> {
    NewComment {
        commit: "abc123",
        branch: None,
        place,
        text,
        is_held: false,
    }
}

fn place() -> CommentPlace {
    CommentPlace {
        path: "src/Page.java".to_owned(),
        side: Side::New,
        line: 12,
        lines_above: 0,
        code: "  save();".to_owned(),
    }
}

fn texts(comments: &[Comment]) -> Vec<&str> {
    comments
        .iter()
        .map(|comment| comment.text.as_str())
        .collect()
}
