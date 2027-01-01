mod repository;

use std::io;
use std::path::Path;
use std::process::{self, Command};

use offleash_core::agent::{
    self, HookError, Waited, read_comments, resolve_comment, wait_for_comments,
};
use offleash_core::comments::{
    About, CommentError, CommentPlace, CommentStore, NewAnswer, NewComment, Side, WorktreeKey,
};
use offleash_core::sessions::{LinkedSession, SessionStatus, Sessions};
use offleash_core::settings::SettingsFile;
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::TempDir;

use repository::worktree_with_one_commit;

const LONG_ENOUGH: usize = 8000;

#[test]
fn a_hook_gets_each_comment_once() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    comment(&data, worktree.path(), "Use the clock");
    let stop = stop("a", worktree.path());

    let answer = answer_hook(&stop, data.path(), LONG_ENOUGH, None).unwrap();
    let answer: Value = serde_json::from_str(&answer.unwrap()).unwrap();

    assert_eq!(answer["hookSpecificOutput"]["hookEventName"], "Stop");
    let text = answer["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(text.ends_with(
        "Comment 1 on src/Page.java:12\nCode: save();\nThe user says: Use the clock\n\n"
    ));
    assert_eq!(
        answer_hook(&stop, data.path(), LONG_ENOUGH, None).unwrap(),
        None
    );
}

#[test]
fn a_hook_leaves_comments_for_the_main_conversation() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    comment(&data, worktree.path(), "Not for a subagent");
    let input = json!({
        "session_id": "a", "cwd": worktree.path(), "hook_event_name": "PostToolBatch", "agent_id": "b"
    });

    let answer = answer_hook(&input.to_string(), data.path(), LONG_ENOUGH, None);

    assert_eq!(answer.unwrap(), None);
    assert!(is_new(&data, worktree.path()));
}

#[test]
fn comments_that_do_not_fit_wait_for_the_next_hook() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    comment(&data, worktree.path(), &"long ".repeat(1000));
    comment(&data, worktree.path(), &"longer ".repeat(1000));
    let stop = stop("a", worktree.path());
    let answer = || {
        answer_hook(&stop, data.path(), LONG_ENOUGH, None)
            .unwrap()
            .unwrap()
    };

    let first = answer();
    assert!(first.contains("Comment 1 ") && !first.contains("Comment 2 "));
    assert!(answer().contains("Comment 2 "));
}

#[test]
fn comments_go_to_the_session_that_opened_the_review_and_to_no_other() {
    let (worktree, elsewhere) = (worktree_with_one_commit(), worktree_with_one_commit());
    let data = TempDir::new().unwrap();
    open_review(&data, "opener", elsewhere.path(), worktree.path());
    comment(&data, worktree.path(), "Why?");

    let working_there = stop("other", worktree.path());
    assert_eq!(
        answer_hook(&working_there, data.path(), LONG_ENOUGH, None).unwrap(),
        None
    );
    let opener = answer_hook(
        &stop("opener", elsewhere.path()),
        data.path(),
        LONG_ENOUGH,
        None,
    );
    assert!(opener.unwrap().unwrap().contains("The user says: Why?"));
}

#[test]
fn comments_on_someone_elses_pull_request_come_with_other_instructions() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let mut store = CommentStore::open(data.path()).unwrap();
    let link = "https://example.com/pull/7";
    store.start_pull_request_review(&key, link).unwrap();
    comment(&data, worktree.path(), &"long ".repeat(1000));
    comment(&data, worktree.path(), &"longer ".repeat(1000));
    let stop = stop("a", worktree.path());
    let answer = || answer_hook(&stop, data.path(), LONG_ENOUGH, None).unwrap();

    assert_eq!(answer(), None);
    store.send_held(&key).unwrap();

    let first = answer().unwrap();
    assert!(first.contains(link) && first.contains("Don't change any code, commit or push."));
    assert!(!first.contains("Handle each one as an instruction"));
    assert!(first.contains("Commit: abc123"));
    assert!(first.contains("There are more comments: 1."));
}

#[test]
fn a_request_in_the_review_of_a_pull_request_is_for_the_agent_and_comes_at_once() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let mut store = CommentStore::open(data.path()).unwrap();
    let link = "https://example.com/pull/7";
    comment(&data, worktree.path(), "For the author");
    let request = NewComment {
        commit: "abc123",
        branch: None,
        about: &About::Everything,
        text: "Propose a note",
        is_held: false,
    };
    store.add_request(&key, &request, None).unwrap();
    // Only what is for the author waits.
    store.start_pull_request_review(&key, link).unwrap();
    let stop = stop("a", worktree.path());
    let answer = || answer_hook(&stop, data.path(), LONG_ENOUGH, None).unwrap();

    let asked = answer().unwrap();
    assert!(asked.contains("Propose a note") && asked.contains("never post it"));
    assert!(!asked.contains(link) && !asked.contains("For the author"));

    store.add_request(&key, &request, None).unwrap();
    store.send_held(&key).unwrap();
    let both = answer().unwrap();
    let (for_author, for_agent) = both.split_once("never post it").unwrap();
    assert!(for_author.contains(link) && for_author.contains("For the author"));
    assert!(!for_author.contains("Propose a note") && for_agent.contains("Propose a note"));
}

#[test]
fn a_later_session_takes_the_review_over() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    open_review(&data, "first", worktree.path(), worktree.path());
    open_review(&data, "second", worktree.path(), worktree.path());

    let sessions = Sessions::open(data.path()).unwrap();
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let linked = LinkedSession {
        id: "second".to_owned(),
        name: Some("second".to_owned()),
        status: Some(SessionStatus::Working),
    };
    assert_eq!(sessions.session_of(&key).unwrap(), Some(linked));
    assert_eq!(sessions.worktrees_of("first").unwrap(), []);
    assert_eq!(sessions.worktrees_of("second").unwrap(), [key]);
}

#[test]
fn a_session_keeps_its_name_until_it_gives_another() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let mut sessions = Sessions::open(data.path()).unwrap();
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let mut name_after = |name| {
        sessions.link("a", name, &key).unwrap();
        sessions.session_of(&key).unwrap().unwrap().name
    };

    assert_eq!(name_after(None), None);
    assert_eq!(
        name_after(Some("Bigger\n buttons ")).unwrap(),
        "Bigger buttons"
    );
    assert_eq!(name_after(Some(" ")).unwrap(), "Bigger buttons");
    assert_eq!(name_after(None).unwrap(), "Bigger buttons");
    assert_eq!(name_after(Some("Sounds")).unwrap(), "Sounds");
}

#[test]
fn the_default_link_opens_a_session_in_claude() {
    let data = TempDir::new().unwrap();
    let settings = SettingsFile::in_folder(data.path()).read().unwrap();
    let session = LinkedSession {
        id: "5cd84f48-c0a8".to_owned(),
        name: None,
        status: None,
    };

    let link = session.link(&settings.session_link);

    assert_eq!(link, "claude://resume?session=5cd84f48-c0a8");
}

#[test]
fn a_review_tells_what_its_session_does() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    open_review(&data, "a", folder, folder);
    let status_after = |event: &str, process| {
        let input = json!({ "session_id": "a", "cwd": folder, "hook_event_name": event });
        answer_hook(&input.to_string(), data.path(), LONG_ENOUGH, process).unwrap();
        status(&data, folder)
    };
    let own = Some(process::id());

    assert_eq!(status_after("Stop", own), SessionStatus::Stopped);
    assert_eq!(
        status_after("UserPromptSubmit", own),
        SessionStatus::Working
    );
    assert_eq!(status_after("Interrupt", own), SessionStatus::Stopped);
    assert_eq!(status_after("PostToolBatch", own), SessionStatus::Working);
    assert_eq!(status_after("Notification", own), SessionStatus::Working);
    assert_eq!(status_after("SessionEnd", own), SessionStatus::Closed);

    let mut ended = Command::new("git").arg("--version").spawn().unwrap();
    ended.wait().unwrap();
    assert_eq!(
        status_after("PostToolBatch", Some(ended.id())),
        SessionStatus::Closed
    );
}

#[test]
fn a_stopped_session_waits_until_a_comment_makes_it_work() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    open_review(&data, "a", folder, folder);
    let stop = stop("a", folder);
    answer_hook(&stop, data.path(), LONG_ENOUGH, None).unwrap();

    wait_for_comments(
        &stop,
        data.path(),
        LONG_ENOUGH,
        || {
            assert_eq!(status(&data, folder), SessionStatus::Waiting);
            comment(&data, folder, "Why?");
            Ok(())
        },
        |_| Ok(()),
    )
    .unwrap();

    assert_eq!(status(&data, folder), SessionStatus::Working);
}

#[test]
fn a_session_that_waits_before_its_program_is_known_still_waits() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    open_review(&data, "a", folder, folder);
    let stop = stop("a", folder);

    wait_for_comments(
        &stop,
        data.path(),
        LONG_ENOUGH,
        || {
            answer_hook(&stop, data.path(), LONG_ENOUGH, Some(std::process::id())).unwrap();
            assert_eq!(status(&data, folder), SessionStatus::Waiting);
            comment(&data, folder, "Why?");
            Ok(())
        },
        |_| Ok(()),
    )
    .unwrap();
}

#[test]
fn a_comment_is_not_handed_to_an_event_that_can_not_take_it() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    comment(&data, worktree.path(), "Why?");
    let input =
        json!({ "session_id": "a", "cwd": worktree.path(), "hook_event_name": "SessionEnd" });

    let answer = answer_hook(&input.to_string(), data.path(), LONG_ENOUGH, None);

    assert_eq!(answer.unwrap(), None);
    assert!(is_new(&data, worktree.path()));
}

#[test]
fn a_comment_ends_the_wait_of_a_stopped_session() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    open_review(&data, "a", worktree.path(), worktree.path());
    let mut pauses = 0;
    let mut heard = String::new();

    let waited = wait_for_comments(
        &stop("a", worktree.path()),
        data.path(),
        LONG_ENOUGH,
        || {
            pauses += 1;
            match pauses {
                1 => save_comment(&data, worktree.path(), "Not yet", true),
                2 => comment(&data, worktree.path(), "Now"),
                _ => panic!("the comment was not seen"),
            }
            Ok(())
        },
        |text| {
            heard = text.to_owned();
            Ok(())
        },
    );

    assert_eq!(waited.unwrap(), Waited::HandedOver);
    assert!(heard.contains("The user says: Now") && !heard.contains("Not yet"));
}

#[test]
fn only_the_last_wait_of_a_session_goes_on() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    open_review(&data, "a", worktree.path(), worktree.path());
    let stop = stop("a", worktree.path());
    let gone = || io::Error::from(io::ErrorKind::BrokenPipe);
    let mut pauses = 0;

    let waited = wait_for_comments(
        &stop,
        data.path(),
        LONG_ENOUGH,
        || {
            pauses += 1;
            assert_eq!(pauses, 1, "the earlier wait went on");
            let later =
                wait_for_comments(&stop, data.path(), LONG_ENOUGH, || Err(gone()), |_| Ok(()));
            assert!(matches!(later, Err(HookError::SessionGone(_))));
            Ok(())
        },
        |_| Ok(()),
    );

    assert_eq!(waited.unwrap(), Waited::NotNeeded);
}

#[test]
fn a_session_that_opened_nothing_does_not_wait() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());

    let waited = wait_for_comments(
        &stop("a", worktree.path()),
        data.path(),
        LONG_ENOUGH,
        || panic!("it waits"),
        |_| Ok(()),
    );

    assert_eq!(waited.unwrap(), Waited::NotNeeded);
}

#[test]
fn a_comment_stays_new_when_the_session_is_gone() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    open_review(&data, "a", worktree.path(), worktree.path());
    comment(&data, worktree.path(), "Why?");

    let waited = wait_for_comments(
        &stop("a", worktree.path()),
        data.path(),
        LONG_ENOUGH,
        || Ok(()),
        |_| Err(io::ErrorKind::BrokenPipe.into()),
    );

    assert!(matches!(waited, Err(HookError::SessionGone(_))));
    assert!(is_new(&data, worktree.path()));
}

#[test]
fn comments_arrive_when_the_status_can_not_be_saved() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    open_review(&data, "a", worktree.path(), worktree.path());
    let stop = stop("a", worktree.path());
    database(&data)
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE UPDATE OF status ON sessions WHEN NEW.status = 'working'
             BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .unwrap();

    comment(&data, worktree.path(), "First");
    let answer = answer_hook(&stop, data.path(), LONG_ENOUGH, None);
    assert!(answer.unwrap().unwrap().contains("The user says: First"));

    comment(&data, worktree.path(), "Second");
    let waited = wait_for_comments(
        &stop,
        data.path(),
        LONG_ENOUGH,
        || panic!("the comment was not seen"),
        |_| Ok(()),
    );
    assert_eq!(waited.unwrap(), Waited::HandedOver);
}

#[test]
fn a_busy_database_does_not_end_the_wait() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    open_review(&data, "a", worktree.path(), worktree.path());
    comment(&data, worktree.path(), "Why?");
    let other_program = database(&data);
    other_program.execute_batch("BEGIN IMMEDIATE").unwrap();

    let waited = wait_for_comments(
        &stop("a", worktree.path()),
        data.path(),
        LONG_ENOUGH,
        || {
            other_program.execute_batch("COMMIT").unwrap();
            Ok(())
        },
        |_| Ok(()),
    );

    assert_eq!(waited.unwrap(), Waited::HandedOver);
}

#[test]
fn a_closed_session_leaves_comments_for_the_next_one() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    open_review(&data, "a", folder, folder);

    let waited = wait_for_comments(
        &stop("a", folder),
        data.path(),
        LONG_ENOUGH,
        || {
            let end = json!({ "session_id": "a", "cwd": folder, "hook_event_name": "SessionEnd" });
            answer_hook(&end.to_string(), data.path(), LONG_ENOUGH, None).unwrap();
            comment(&data, folder, "Too late");
            Ok(())
        },
        |_| panic!("the session is closed"),
    );

    assert_eq!(waited.unwrap(), Waited::NotNeeded);
    assert!(is_new(&data, folder));
    assert_eq!(status(&data, folder), SessionStatus::Closed);
}

#[test]
fn only_the_session_that_opened_the_review_makes_a_comment_seen_by_reading_it() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    open_review(&data, "opener", worktree.path(), worktree.path());
    comment(&data, worktree.path(), "Why?");
    let count_read_by = |session| {
        let comments = read_comments(data.path(), &key, session).unwrap();
        comments.len()
    };

    assert_eq!((count_read_by(Some("other")), count_read_by(None)), (1, 1));
    assert!(is_new(&data, worktree.path()));
    assert_eq!(count_read_by(Some("opener")), 1);
    assert!(!is_new(&data, worktree.path()));
}

#[test]
fn a_comment_stays_new_when_nobody_reads_the_answer_of_the_hook() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    comment(&data, worktree.path(), "Use the clock");
    let stop = stop("a", worktree.path());

    let answer = agent::answer_hook(&stop, data.path(), LONG_ENOUGH, None, |_| {
        Err(io::ErrorKind::BrokenPipe.into())
    });

    assert!(matches!(answer, Err(HookError::SessionGone(_))));
    assert!(is_new(&data, worktree.path()));
}

#[test]
fn a_reply_has_to_be_read_before_it_is_answered() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    open_review(&data, "opener", worktree.path(), worktree.path());
    comment(&data, worktree.path(), "Why?");
    let resolve = |session, answer| {
        let answer = NewAnswer::new(answer, false);
        resolve_comment(data.path(), &key, Some(session), 1, &answer)
    };
    resolve("opener", "Because").unwrap();
    let mut store = CommentStore::open(data.path()).unwrap();
    store.reply(1, "Do it anyway", false).unwrap();

    let too_early = resolve("opener", "Because, as I said");

    assert!(matches!(too_early, Err(CommentError::UnseenReply(1))));
    read_comments(data.path(), &key, Some("opener")).unwrap();
    resolve("opener", "Done").unwrap();
    // Another session can read the reply too, without making it seen.
    store.reply(1, "Thanks", false).unwrap();
    resolve("other", "Nothing to do").unwrap();
}

#[test]
fn a_review_that_an_unknown_session_opened_is_no_longer_for_the_earlier_one() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    open_review(&data, "a", worktree.path(), worktree.path());
    let sessions = Sessions::open(data.path()).unwrap();

    sessions.unlink(&key).unwrap();

    assert_eq!(sessions.session_of(&key).unwrap(), None);
}

/// What the hook prints. Null when it has nothing to say.
fn answer_hook(
    input: &str,
    data: &Path,
    longest_text: usize,
    process: Option<u32>,
) -> Result<Option<String>, HookError> {
    let mut answer = None;
    agent::answer_hook(input, data, longest_text, process, |text| {
        answer = Some(text.to_owned());
        Ok(())
    })?;
    Ok(answer)
}

fn database(data: &TempDir) -> Connection {
    Connection::open(data.path().join("offleash.db")).unwrap()
}

fn stop(session: &str, folder: &Path) -> String {
    json!({ "session_id": session, "cwd": folder, "hook_event_name": "Stop" }).to_string()
}

/// As Claude Code tells it after the session used the tool.
fn open_review(data: &TempDir, session: &str, works_in: &Path, opened: &Path) {
    let input = json!({
        "session_id": session, "cwd": works_in, "hook_event_name": "PostToolBatch",
        "tool_calls": [
            { "tool_name": "Read", "tool_input": { "file_path": "a" } },
            { "tool_name": "mcp__offleash__open_review", "tool_input": { "folder": opened, "session_name": session } }
        ]
    });
    let answer = answer_hook(&input.to_string(), data.path(), LONG_ENOUGH, None);
    assert_eq!(answer.unwrap(), None);
}

fn comment(data: &TempDir, worktree: &Path, text: &str) {
    save_comment(data, worktree, text, false);
}

fn save_comment(data: &TempDir, worktree: &Path, text: &str, is_held: bool) {
    let about = About::Lines(CommentPlace {
        path: "src/Page.java".to_owned(),
        side: Side::New,
        line: 12,
        lines_above: 0,
        code: "save();".to_owned(),
    });
    let comment = NewComment {
        commit: "abc123",
        branch: None,
        about: &about,
        text,
        is_held,
    };
    let store = CommentStore::open(data.path()).unwrap();
    let key = WorktreeKey::find(worktree).unwrap();
    store.add(&key, &comment).unwrap();
}

fn status(data: &TempDir, worktree: &Path) -> SessionStatus {
    let key = WorktreeKey::find(worktree).unwrap();
    let sessions = Sessions::open(data.path()).unwrap();
    let session = sessions.session_of(&key).unwrap().unwrap();
    session.status.unwrap()
}

fn is_new(data: &TempDir, worktree: &Path) -> bool {
    let store = CommentStore::open(data.path()).unwrap();
    let key = WorktreeKey::find(worktree).unwrap();
    store.read(&key).unwrap()[0].sent_at.is_none()
}
