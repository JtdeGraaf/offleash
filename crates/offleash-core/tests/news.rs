mod repository;

use std::time::Duration;

use offleash_core::agent;
use offleash_core::comments::{
    About, CommentPlace, CommentStore, NewAnswer, NewComment, Side, WorktreeKey,
};
use offleash_core::news::NewsKind::{self, Answered, NeedsUser, Stopped};
use offleash_core::news::NewsReader;
use serde_json::json;
use tempfile::TempDir;

use repository::worktree_with_one_commit;

const ANY_WORK: Duration = Duration::ZERO;

struct Desk {
    worktree: TempDir,
    data: TempDir,
    reader: NewsReader,
}

#[test]
fn what_an_agent_did_is_told_once_when_it_stops() {
    let mut desk = Desk::with_a_session();
    let ids = [desk.comment(), desk.comment()];

    desk.hook("UserPromptSubmit");
    assert_eq!(desk.news(ANY_WORK), []);
    desk.answer(ids[0], false);
    assert_eq!(desk.news(ANY_WORK), []);
    desk.answer(ids[1], true);
    assert_eq!(desk.news(ANY_WORK), []);
    desk.hook("Stop");

    assert_eq!(desk.news(ANY_WORK), [NeedsUser(1)]);
    assert_eq!(desk.news(ANY_WORK), []);
}

#[test]
fn an_agent_that_only_talked_for_a_moment_is_no_news() {
    let mut desk = Desk::with_a_session();
    let long = Duration::from_secs(1000);

    desk.hook("UserPromptSubmit");
    assert_eq!(desk.news(long), []);
    desk.hook("Stop");
    assert_eq!(desk.news(long), []);

    desk.hook("UserPromptSubmit");
    assert_eq!(desk.news(ANY_WORK), []);
    desk.hook("Stop");
    assert_eq!(desk.news(ANY_WORK), [Stopped]);
}

#[test]
fn an_answer_counts_also_after_the_user_closed_another_one() {
    let mut desk = Desk::with_a_session();
    let ids = [desk.comment(), desk.comment()];
    desk.answer(ids[0], false);
    assert_eq!(desk.news(ANY_WORK), [Answered(1)]);

    desk.hook("UserPromptSubmit");
    assert_eq!(desk.news(ANY_WORK), []);
    desk.comments().close(ids[0]).unwrap();
    assert_eq!(desk.news(ANY_WORK), []);
    desk.answer(ids[1], false);
    desk.hook("Stop");

    assert_eq!(desk.news(ANY_WORK), [Answered(1)]);
}

#[test]
fn without_hooks_every_answer_is_told_but_not_those_from_before() {
    let mut desk = Desk::new();
    let ids = [desk.comment(), desk.comment()];
    desk.answer(ids[0], false);
    assert_eq!(desk.news(ANY_WORK), []);

    desk.answer(ids[1], false);

    assert_eq!(desk.news(ANY_WORK), [Answered(2)]);
}

#[test]
fn a_session_the_user_closed_is_no_news() {
    let mut desk = Desk::with_a_session();
    desk.hook("UserPromptSubmit");
    assert_eq!(desk.news(ANY_WORK), []);

    desk.hook("SessionEnd");

    assert_eq!(desk.news(ANY_WORK), []);
}

impl Desk {
    fn new() -> Self {
        let data = TempDir::new().unwrap();
        Self {
            worktree: worktree_with_one_commit(),
            reader: NewsReader::open(data.path()).unwrap(),
            data,
        }
    }

    /// It opened the review and stopped, and that was read already.
    fn with_a_session() -> Self {
        let mut desk = Self::new();
        let opened = json!([{
            "tool_name": "mcp__offleash__open_review",
            "tool_input": { "folder": desk.worktree.path(), "session_name": "Fix login" }
        }]);
        desk.run_hook(json!({ "hook_event_name": "PostToolBatch", "tool_calls": opened }));
        desk.hook("Stop");
        assert_eq!(desk.news(ANY_WORK), []);
        desk
    }

    fn news(&mut self, shortest_work: Duration) -> Vec<NewsKind> {
        let news = self.reader.read(shortest_work).unwrap();
        news.into_iter()
            .map(|news| {
                assert_eq!(news.worktree, self.key());
                news.kind
            })
            .collect()
    }

    fn hook(&self, event: &str) {
        self.run_hook(json!({ "hook_event_name": event }));
    }

    fn run_hook(&self, mut input: serde_json::Value) {
        input["session_id"] = "a".into();
        input["cwd"] = json!(self.worktree.path());
        let ignore = |_: &str| Ok(());
        agent::answer_hook(&input.to_string(), self.data.path(), 8000, None, ignore).unwrap();
    }

    fn key(&self) -> WorktreeKey {
        WorktreeKey::find(self.worktree.path()).unwrap()
    }

    fn comments(&self) -> CommentStore {
        CommentStore::open(self.data.path()).unwrap()
    }

    fn comment(&self) -> i64 {
        let about = About::Lines(CommentPlace {
            path: "notes.txt".to_owned(),
            side: Side::New,
            line: 1,
            lines_above: 0,
            code: "first".to_owned(),
        });
        let comment = NewComment {
            commit: "abc123",
            branch: None,
            about: &about,
            text: "Why?",
            is_held: false,
        };
        let store = self.comments();
        store.add(&self.key(), &comment).unwrap();
        store.read(&self.key()).unwrap().last().unwrap().id
    }

    fn answer(&self, id: i64, needs_user: bool) {
        let mut store = self.comments();
        store
            .resolve(&self.key(), id, &NewAnswer::new("Done", needs_user))
            .unwrap();
    }
}
