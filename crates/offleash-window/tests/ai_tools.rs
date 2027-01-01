//! Runs the real program the way an AI tool does.

#[path = "../../offleash-core/tests/repository/mod.rs"]
mod repository;

use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{MAIN_SEPARATOR_STR, Path};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread;
use std::time::Duration;

use offleash_core::comments::{About, CommentPlace, CommentStore, NewComment, Side, WorktreeKey};
use offleash_core::discussions::Discussions;
use offleash_core::notes::{NewNote, NotePlace, NoteStore, Proposal, WrittenPattern};
use offleash_core::open_tabs::{OpenTabs, SavedTab, SavedTabs};
use offleash_core::page_requests::{Answer, PageRequest, PageRequests};
use offleash_core::pull_requests::PullRequestMarks;
use offleash_core::sessions::{LinkedSession, SessionStatus, Sessions};
use offleash_core::settings::SettingsFile;
use offleash_core::window::{WindowRequest, WindowRequests, claim_window};
use serde_json::{Value, json};
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

const SESSION: &str = "0d9c";

#[test]
fn an_ai_tool_reads_and_resolves_comments() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    let key = add_comment(folder, data.path(), "Keep this");
    let mut tool = AiTool::start(data.path());

    assert_eq!(
        tool.call("get_comments", &json!({ "folder": folder })),
        "Comment 1 on notes.txt:1 (a removed line)\nCode: first\nThe user says: Keep this\n\n"
    );
    let handled = json!({ "folder": folder, "id": 1, "answer": "Put it back", "needs_user": true });
    assert_eq!(
        tool.call("resolve_comment", &handled),
        "Comment 1 is marked as handled."
    );
    assert_eq!(
        tool.call("resolve_comment", &handled),
        "there is no open comment 1 in this worktree"
    );

    let store = CommentStore::open(data.path()).unwrap();
    let answered = store.read(&key).unwrap().remove(0);
    assert_eq!(answered.answer.as_deref(), Some("Put it back"));
    assert!(answered.needs_user);
}

#[test]
fn an_ai_tool_says_which_pull_requests_are_ready() {
    let data = TempDir::new().unwrap();
    let mut tool = AiTool::start(data.path());
    let mark = |link: &str, is_ready: bool, reason: &str| {
        let commit = "ABCDEF1";
        json!({ "link": link, "commit": commit, "is_ready": is_ready, "reason": reason })
    };

    let nothing = tool.call("list_pull_requests", &json!({}));
    assert!(nothing.starts_with("No open pull requests."), "{nothing}");
    // One mistake saves nothing.
    let marks = [
        mark("https://a/1", true, "Fine"),
        mark("https://a/2", false, " "),
    ];
    assert_eq!(
        tool.call("mark_pull_requests", &json!({ "marks": marks })),
        "give a reason, so the user knows why https://a/2 is not ready"
    );
    let read = || {
        let marks = PullRequestMarks::open(data.path()).unwrap();
        let marks = marks.read().unwrap().into_iter();
        let marks = marks.map(|(link, mark)| (link, mark.is_ready, mark.reason, mark.head_commit));
        let mut marks: Vec<_> = marks.collect();
        marks.sort();
        marks
    };
    assert_eq!(read(), []);

    let marks = [
        mark("https://a/1", true, "Both\nreviews are in"),
        mark("https://a/2", false, "The build fails"),
    ];
    assert_eq!(
        tool.call("mark_pull_requests", &json!({ "marks": marks })),
        "The user sees it in Offleash. Ready: 1. Not yet: 1."
    );
    let saved = |link: &str, is_ready: bool, reason: &str| {
        let commit = "abcdef1".to_owned();
        (link.to_owned(), is_ready, reason.to_owned(), commit)
    };
    let expected = [
        saved("https://a/1", true, "Both reviews are in"),
        saved("https://a/2", false, "The build fails"),
    ];
    assert_eq!(read(), expected);
}

#[test]
fn an_ai_tool_finds_a_worktree_and_shows_it_in_the_open_window() {
    let (repository, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let elsewhere = TempDir::new().unwrap();
    let path = elsewhere.path().join("share");
    let shown_path = path.to_str().unwrap();
    let branch = "feat/HUUS-142-share";
    run_git(
        repository.path(),
        &["worktree", "add", "--quiet", "-b", branch, shown_path],
    );
    SettingsFile::in_folder(data.path())
        .add_repository(repository.path())
        .unwrap();
    // As if the window is open, so the test doesn't start one.
    let _lock = claim_window(data.path()).unwrap().unwrap();
    let mut tool = AiTool::start(data.path());

    let all = tool.call("list_worktrees", &json!({}));
    assert_eq!(all.lines().count(), 2, "{all}");
    let found = tool.call("list_worktrees", &json!({ "search": "huus-142" }));
    let listed_path = found.split(" | ").nth(2).unwrap();
    assert_eq!(found.lines().count(), 1, "{found}");
    assert_eq!(
        Path::new(listed_path).canonicalize().unwrap(),
        path.canonicalize().unwrap()
    );

    let shown = json!({
        "folder": path, "session_name": "Share a list", "file": own_path("src/Page.java"), "line": 3
    });
    assert_eq!(
        tool.call("open_review", &shown),
        format!("Offleash shows {listed_path}.")
    );
    let requests = WindowRequests::open(data.path()).unwrap();
    assert_eq!(
        requests.take().unwrap(),
        [WindowRequest {
            worktree: Some(listed_path.into()),
            base: None,
            path: Some("src/Page.java".to_owned()),
            line: Some(3),
            together: Vec::new(),
        }]
    );
    let sessions = Sessions::open(data.path()).unwrap();
    let linked = sessions.session_of(&WorktreeKey::find(&path).unwrap());
    let session = LinkedSession {
        id: SESSION.to_owned(),
        name: Some("Share a list".to_owned()),
        status: None,
    };
    assert_eq!(linked.unwrap(), Some(session));
}

#[test]
fn an_ai_tool_gets_comments_on_someone_elses_pull_request_after_the_review() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    let _lock = claim_window(data.path()).unwrap().unwrap();
    let mut tool = AiTool::start(data.path());
    let open = |base: &str, link: &str| json!({ "folder": folder, "session_name": "Review", "base": base, "pull_request": link });
    let link = "https://example.com/pull/7";

    let wrong_link = tool.call("open_review", &open("main", "file:///C:/a.exe"));
    assert_eq!(
        wrong_link,
        "file:///C:/a.exe is not a link that starts with https://."
    );
    let wrong_base = tool.call("open_review", &open("nowhere", link));
    assert_eq!(wrong_base, "there is no branch or commit nowhere");
    let requests = WindowRequests::open(data.path()).unwrap();
    assert_eq!(requests.take().unwrap(), []);

    tool.call("open_review", &open("main", link));
    let asked = requests.take().unwrap().remove(0);
    assert_eq!(asked.base.as_deref(), Some("main"));

    let key = add_comment(folder, data.path(), "Keep this");
    let place = json!({ "folder": folder });
    assert_eq!(
        tool.call("get_comments", &place),
        "There are no open comments."
    );
    let store = CommentStore::open(data.path()).unwrap();
    store.send_held(&key).unwrap();
    let comments = tool.call("get_comments", &place);
    assert!(comments.contains(link), "{comments}");
    assert!(
        comments.contains("They are for its author, not work for you."),
        "{comments}"
    );
    assert!(
        comments.ends_with("The user says: Keep this\n\n"),
        "{comments}"
    );
}

#[test]
fn an_ai_tool_adds_what_is_on_the_pull_request_as_notes_and_not_as_work() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    let file = data.path().join("discussions.json");
    let message =
        json!({ "author": "kim", "text": "Why?", "link": "https://a/1", "written_at": 1 });
    let written = json!({ "is_resolved": true, "messages": [message] });
    fs::write(&file, written.to_string()).unwrap();
    let mut tool = AiTool::start(data.path());

    let added = json!({ "folder": folder, "file": file });
    assert_eq!(
        tool.call("set_pull_request_comments", &added),
        "Discussions in the review: 1. Resolved ones among them: 1."
    );

    let key = WorktreeKey::find(folder).unwrap();
    let discussions = Discussions::open(data.path()).unwrap();
    let saved = discussions.read(&key, Some("main")).unwrap();
    assert_eq!(saved[0].messages[0].text, "Why?");
    assert_eq!(
        tool.call("get_comments", &json!({ "folder": folder })),
        "There are no open comments."
    );
}

#[test]
fn an_ai_tool_arranges_the_groups() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    let mut tool = AiTool::start(data.path());
    let place = json!({ "folder": folder });
    assert_eq!(
        tool.call("get_groups", &place),
        "There are no changes since main."
    );

    fs::create_dir(folder.join("src")).unwrap();
    fs::write(folder.join("src/Page.java"), "class Page {}\n").unwrap();
    fs::write(folder.join("src/Store.java"), "class Store {}\n").unwrap();
    fs::write(folder.join("notes.txt"), "second").unwrap();
    let own = tool.call("get_groups", &place);
    assert!(
        own.contains("src/Page.java") && !own.contains("AI tool"),
        "{own}"
    );

    let arrange = |files: &[&str]| {
        let group =
            json!({ "title": " Pages\nfirst ", "note": "Look at the name", "files": files });
        json!({ "folder": folder, "groups": [group] })
    };
    assert_eq!(
        tool.call(
            "set_groups",
            &arrange(&[&own_path("src/Store.java"), "src/Page.java"])
        ),
        "Groups saved: 1. Changed files that are not in them: 1."
    );
    let arranged = "1. Pages first (arranged by an AI tool)\n   Look at the name\n   src/Store.java\n   src/Page.java\n2. (settings)\n   notes.txt\n";
    let shown = tool.call("get_groups", &place);
    assert_eq!(shown, arranged);

    assert_eq!(
        tool.call("set_groups", &arrange(&["src/Gone.java"])),
        "these files are not among the changes: src/Gone.java"
    );
    assert_eq!(tool.call("get_groups", &place), shown);

    let none = json!({ "folder": folder, "groups": [] });
    assert_eq!(
        tool.call("set_groups", &none),
        "Offleash uses its own groups again."
    );
    assert_eq!(tool.call("get_groups", &place), own);
}

#[test]
fn an_ai_tool_groups_what_the_user_sees() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    run_git(folder, &["switch", "--quiet", "--create", "step-1"]);
    fs::write(folder.join("one.txt"), "1").unwrap();
    commit(folder);
    run_git(folder, &["switch", "--quiet", "--create", "step-2"]);
    fs::write(folder.join("two.txt"), "2").unwrap();
    commit(folder);
    let mut tool = AiTool::start(data.path());
    let mut groups = || tool.call("get_groups", &json!({ "folder": folder }));
    let has_first_step = groups().contains("one.txt");

    let tab = SavedTab {
        together: None,
        folder: folder.to_owned(),
        branch: Some("step-2".to_owned()),
        is_checked_out: true,
        base: "main".to_owned(),
    };
    let saved = SavedTabs {
        tabs: vec![tab],
        shown: Some(0),
    };
    OpenTabs::open(data.path()).unwrap().save(&saved).unwrap();

    let shown = groups();
    assert!(!has_first_step && shown.contains("one.txt") && shown.contains("two.txt"));
}

#[test]
fn a_mistake_in_the_settings_does_not_stop_comments() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    add_comment(worktree.path(), data.path(), "Keep this");
    fs::write(data.path().join("settings.json"), "{ no settings").unwrap();

    let (code, answer) = run_hook(data.path(), &stop(worktree.path()));

    assert!(code == 0 && answer.contains("Keep this"), "{answer}");
}

#[test]
fn an_ai_tool_is_asked_to_explain_a_large_change_until_it_has_done_so() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    let _lock = claim_window(data.path()).unwrap().unwrap();
    let mut tool = AiTool::start(data.path());
    let shown = json!({ "folder": folder, "session_name": "Notes" });
    let names: Vec<String> = (1..=5).map(|number| format!("{number}.txt")).collect();
    for name in &names[..4] {
        fs::write(folder.join(name), "new").unwrap();
    }
    let answer = tool.call("open_review", &shown);
    assert_eq!(answer.lines().count(), 1, "{answer}");
    fs::write(folder.join(&names[4]), "new").unwrap();

    let answer = tool.call("open_review", &shown);

    assert!(answer.contains("5 changed files"), "{answer}");
    assert!(answer.contains("`set_groups`"), "{answer}");
    let groups = json!([{ "title": "Take notes", "files": names }]);
    tool.call("set_groups", &json!({ "folder": folder, "groups": groups }));
    let answer = tool.call("open_review", &shown);
    assert_eq!(answer.lines().count(), 1, "{answer}");
}

#[test]
fn an_ai_tool_proposes_a_web_app_and_never_sees_the_values_of_the_user() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path().canonicalize().unwrap();
    let own = json!({ "rendering": { "web": { "apps": [{
        "repository": folder, "folder": "", "install": [], "installWhenChanged": [], "start": ["npm", "{port}"],
        "environment": { "API_KEY": "very-secret" }, "address": "http://localhost:5173", "pages": ["/"],
    }] } } });
    std::fs::write(data.path().join("settings.json"), own.to_string()).unwrap();
    let _lock = claim_window(data.path()).unwrap().unwrap();
    let mut tool = AiTool::start(data.path());

    let told = tool.call("get_web_app", &json!({ "folder": folder }));
    assert!(
        told.contains("API_KEY") && !told.contains("very-secret"),
        "{told}"
    );

    let mut proposal = json!({
        "folder": folder, "app_folder": "", "install": ["npm", "ci"], "install_when_changed": ["package-lock.json"],
        "start": ["npm", "run", "dev"], "address": "http://localhost:5173", "pages": ["/"],
    });
    let refused = tool.call("propose_web_app", &proposal);
    assert!(refused.contains("{port}"), "{refused}");

    // The window of the user, which only this worktree belongs to.
    let (key, data_folder) = (WorktreeKey::find(&folder).unwrap(), data.path().to_owned());
    let window = std::thread::spawn(move || {
        let requests = PageRequests::open(&data_folder).unwrap();
        loop {
            let taken = requests.take(&key).unwrap().pop();
            if let Some((id, request)) = taken {
                let answer = Answer {
                    text: "They see it.".to_owned(),
                    picture: None,
                };
                requests.answer(id, &answer).unwrap();
                return request;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    proposal["start"] = json!(["npm", "run", "dev", "--", "--port", "{port}"]);
    let told = tool.call("propose_web_app", &proposal);
    assert!(told.starts_with("They see it."), "{told}");
    assert_eq!(window.join().unwrap(), PageRequest::ShowProposal);
    // It only waits. The user decides.
    let settings = SettingsFile::in_folder(data.path()).read().unwrap();
    assert_eq!(settings.rendering.web.apps[0].start, ["npm", "{port}"]);
    let requests = PageRequests::open(data.path()).unwrap();
    assert_eq!(requests.proposals().unwrap()[0].install, ["npm", "ci"]);
}

#[test]
fn pages_that_nobody_opened_can_not_be_looked_at() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let _lock = claim_window(data.path()).unwrap().unwrap();
    let mut tool = AiTool::start(data.path());

    let told = tool.call("look_at_pages", &json!({ "folder": worktree.path() }));

    assert!(told.contains("not open"), "{told}");
    // Looking opens no review.
    let requests = WindowRequests::open(data.path()).unwrap();
    assert!(requests.take().unwrap().is_empty());
}

#[test]
fn a_folder_without_git_can_not_be_shown() {
    let (folder, data) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let _lock = claim_window(data.path()).unwrap().unwrap();
    let mut tool = AiTool::start(data.path());

    let answer = tool.call(
        "open_review",
        &json!({ "folder": folder.path(), "session_name": "Notes" }),
    );

    assert!(answer.starts_with("git failed: "), "{answer}");
    let requests = WindowRequests::open(data.path()).unwrap();
    assert_eq!(requests.take().unwrap(), []);
}

#[test]
fn the_hook_hands_over_a_comment_and_reports_its_own_mistakes() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    add_comment(worktree.path(), data.path(), "Keep this");
    let input = stop(worktree.path());

    let (code, answer) = run_hook(data.path(), &input);
    assert!(code == 0 && answer.contains("Keep this"), "{answer}");
    assert_eq!(run_hook(data.path(), &input), (0, String::new()));
    assert_eq!(run_hook(data.path(), "no json"), (1, String::new()));
}

#[test]
fn a_comment_wakes_the_session_that_opened_the_review() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let mut sessions = Sessions::open(data.path()).unwrap();
    sessions.link(SESSION, None, &key).unwrap();
    let waiting = start_with_input(data.path(), "wait", &stop(worktree.path()));

    add_comment(worktree.path(), data.path(), "Keep this");

    let output = waiting.wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    // The code that tells Claude Code to go on.
    assert_eq!(output.status.code(), Some(2));
    assert!(text.contains("The user says: Keep this"), "{text}");
}

#[test]
fn waiting_ends_when_the_session_is_gone() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let mut sessions = Sessions::open(data.path()).unwrap();
    sessions.link(SESSION, None, &key).unwrap();
    let mut waiting = start_with_input(data.path(), "wait", &stop(worktree.path()));

    run_hook(data.path(), &stop(worktree.path()));
    let status = || sessions.session_of(&key).unwrap().unwrap().status.unwrap();
    while status() != SessionStatus::Waiting {
        thread::sleep(Duration::from_millis(20));
    }

    drop(waiting.stdout.take());

    assert_eq!(waiting.wait().unwrap().code(), Some(1));
    assert_eq!(status(), SessionStatus::Stopped);
}

fn stop(folder: &Path) -> String {
    json!({ "session_id": SESSION, "cwd": folder, "hook_event_name": "Stop" }).to_string()
}

#[test]
fn an_ai_tool_checks_its_changes_against_the_notes_of_the_user() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    run_git(folder, &["switch", "--quiet", "--create", "work"]);
    let by_hand = "let a = date.format(\"%d\");\nlet b = list.format(\"%s\");\n";
    fs::write(folder.join("a.rs"), by_hand).unwrap();
    let key = add_comment(folder, data.path(), "Use our date helper");
    let place = NotePlace::find(folder, Some("work".to_owned())).unwrap();
    let mut notes = NoteStore::open(data.path()).unwrap();
    let note = NewNote {
        text: "Use our date helper".to_owned(),
        pattern: written(r"\.format\(", "*.rs"),
        repository: None,
    };
    notes.add(&note, 1, &place.repository).unwrap();
    let _lock = claim_window(data.path()).unwrap().unwrap();
    let mut tool = AiTool::start(data.path());
    let here = json!({ "folder": folder });
    let open = json!({ "folder": folder, "session_name": "Dates" });
    let answer = |line: usize, reason: &str| json!({ "folder": folder, "note": 1, "file": "a.rs", "line": line, "reason": reason });

    assert_eq!(
        tool.call("get_notes", &here),
        "Note 1: Use our date helper\nPattern: \\.format\\(\nFiles: *.rs\n\n"
    );
    let asked = tool.call("open_review", &open);
    assert!(asked.contains("2 lines of this change"), "{asked}");
    let found = tool.call("check_notes", &here);
    let lines = "Found at a.rs:1: let a = date.format(\"%d\");\nFound at a.rs:2: let b = list.format(\"%s\");\n";
    assert!(found.contains(lines), "{found}");

    // One is fixed, and the other one is not about a date.
    fs::write(
        folder.join("a.rs"),
        by_hand.replace("date.format", "helper"),
    )
    .unwrap();
    let refused = tool.call("answer_note", &answer(1, "It is a list"));
    assert!(refused.contains("finds nothing at a.rs:1"), "{refused}");
    assert_eq!(
        tool.call("answer_note", &answer(2, " ")),
        "The user needs a reason."
    );
    assert_eq!(
        tool.call("answer_note", &answer(2, "It is a list")),
        "The user sees the note with your reason."
    );
    assert_eq!(
        tool.call("check_notes", &here),
        "No note is left to look at in your changes."
    );
    let asked = tool.call("open_review", &open);
    assert!(!asked.contains("look like something"), "{asked}");

    // The same in the work of someone else is not for an agent to fix.
    fs::write(folder.join("a.rs"), "let c = date.format(1);\n").unwrap();
    let mut comments = CommentStore::open(data.path()).unwrap();
    comments
        .start_pull_request_review(&key, "https://example.com/pull/7")
        .unwrap();
    let asked = tool.call("open_review", &open);
    assert!(!asked.contains("look like something"), "{asked}");
    assert_eq!(
        tool.call("check_notes", &here),
        "These are the changes of someone else, so they are not yours to fix."
    );
}

#[test]
fn an_ai_tool_only_proposes_what_to_remember() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    add_comment(folder, data.path(), "Say what it is");
    let mut tool = AiTool::start(data.path());
    let propose = |comment: usize, pattern: &str| json!({ "folder": folder, "comment": comment, "note": "Say what it is", "pattern": pattern, "files": "*.txt" });

    let wrong = tool.call("propose_note", &propose(1, "("));
    assert!(wrong.contains("not a regular expression"), "{wrong}");
    assert_eq!(
        tool.call("propose_note", &propose(7, "first")),
        "There is no comment 7 in this worktree."
    );
    let missed = tool.call("propose_note", &propose(1, "nowhere"));
    assert!(missed.contains("does NOT find the code"), "{missed}");
    assert_eq!(
        tool.call("propose_note", &propose(1, "first")),
        "The user sees your proposal, and decides about it.\nLines it finds in the repository now: 1.\nnotes.txt:1: first\n"
    );

    let mut notes = NoteStore::open(data.path()).unwrap();
    assert_eq!(notes.read_all().unwrap(), []);
    let proposal = Proposal {
        comment: 1,
        text: "Say what it is".to_owned(),
        pattern: written("first", "*.txt"),
    };
    let place = NotePlace::find(folder, None).unwrap();
    assert_eq!(notes.read_proposals(&place).unwrap(), [proposal]);

    notes.decline(1).unwrap();
    assert_eq!(
        tool.call("propose_note", &propose(1, "first")),
        "The user doesn't want to remember this comment."
    );

    add_comment(folder, data.path(), "Remembered by hand");
    let note = NewNote {
        text: "Say what it is".to_owned(),
        pattern: written("first", ""),
        repository: None,
    };
    notes.add(&note, 2, &place.repository).unwrap();
    assert_eq!(
        tool.call("propose_note", &propose(2, "first")),
        "The user remembers this comment already."
    );
}

#[test]
fn an_ai_tool_is_asked_for_a_pattern_until_there_is_one() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    let mut notes = NoteStore::open(data.path()).unwrap();
    let note = |pattern: &str| NewNote {
        text: "Be kind".to_owned(),
        pattern: written(pattern, ""),
        repository: None,
    };
    notes.add_all(&[note(""), note("has one")]).unwrap();
    let _lock = claim_window(data.path()).unwrap().unwrap();
    let mut tool = AiTool::start(data.path());
    let here = json!({ "folder": folder });
    let open = json!({ "folder": folder, "session_name": "Kind" });
    let propose =
        |note: i64| json!({ "folder": folder, "note": note, "pattern": "first", "files": "*.txt" });

    let asked = tool.call("open_review", &open);
    assert!(asked.contains("without a pattern: 1"), "{asked}");
    let read = tool.call("get_notes", &here);
    assert!(
        read.starts_with("Note 1: Be kind\nPattern: none yet."),
        "{read}"
    );
    assert_eq!(
        tool.call("propose_pattern", &propose(1)),
        "The user sees your proposal, and decides about it.\nLines it finds in the repository now: 1.\nnotes.txt:1: first\n"
    );
    assert_eq!(
        tool.call("propose_pattern", &propose(2)),
        "This note has a pattern already. Only the user changes it."
    );
    let asked = tool.call("open_review", &open);
    assert!(!asked.contains("without a pattern"), "{asked}");

    notes.decline_pattern(1).unwrap();
    assert_eq!(
        tool.call("propose_pattern", &propose(1)),
        "The user doesn't want a pattern for this note."
    );
}

#[test]
fn an_ai_tool_hears_about_a_few_lines_at_a_time() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    fs::write(folder.join("a.rs"), "date.format()\n".repeat(25)).unwrap();
    let place = NotePlace::find(folder, None).unwrap();
    let mut notes = NoteStore::open(data.path()).unwrap();
    let note = NewNote {
        text: "Use our date helper".to_owned(),
        pattern: written("format", ""),
        repository: None,
    };
    notes.add(&note, 1, &place.repository).unwrap();
    let mut tool = AiTool::start(data.path());

    let found = tool.call("check_notes", &json!({ "folder": folder }));

    assert_eq!(found.matches("Found at a.rs:").count(), 20);
    assert!(found.contains("There are more lines: 5."), "{found}");
}

#[test]
fn an_ai_tool_is_asked_whether_a_comment_is_a_rule() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let folder = worktree.path();
    for text in ["A question", "A rule", "Declined before"] {
        add_comment(folder, data.path(), text);
    }
    let mut notes = NoteStore::open(data.path()).unwrap();
    notes.decline(3).unwrap();
    let mut tool = AiTool::start(data.path());
    let mut is_asked = |id: i64, needs_user: bool| {
        let handled =
            json!({ "folder": folder, "id": id, "answer": "Done", "needs_user": needs_user });
        let told = tool.call("resolve_comment", &handled);
        assert!(
            told.starts_with(&format!("Comment {id} is marked as handled.")),
            "{told}"
        );
        told.contains("propose_note")
    };

    assert!(!is_asked(1, true));
    assert!(is_asked(2, false));
    assert!(!is_asked(3, false));
}

fn written(code: &str, files: &str) -> WrittenPattern {
    WrittenPattern {
        code: code.to_owned(),
        files: files.to_owned(),
    }
}

fn add_comment(folder: &Path, data: &Path, text: &str) -> WorktreeKey {
    let key = WorktreeKey::find(folder).unwrap();
    let about = About::Lines(CommentPlace {
        path: "notes.txt".to_owned(),
        side: Side::Old,
        line: 1,
        lines_above: 0,
        code: "first".to_owned(),
    });
    let store = CommentStore::open(data).unwrap();
    let comment = NewComment {
        commit: "abc123",
        branch: None,
        about: &about,
        text,
        is_held: false,
    };
    store.add(&key, &comment).unwrap();
    key
}

fn offleash(data: &Path, command: &str) -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_offleash"));
    program
        .arg(command)
        .env("OFFLEASH_DATA", data)
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    program
}

fn start_with_input(data: &Path, command: &str, input: &str) -> Child {
    let mut program = offleash(data, command).spawn().unwrap();
    let mut stdin = program.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    program
}

fn run_hook(data: &Path, input: &str) -> (i32, String) {
    let hook = start_with_input(data, "hook", input);
    let output = hook.wait_with_output().unwrap();
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
    )
}

struct AiTool {
    program: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl AiTool {
    fn start(data: &Path) -> Self {
        let mut program = offleash(data, "mcp").spawn().unwrap();
        let mut tool = Self {
            input: program.stdin.take().unwrap(),
            output: BufReader::new(program.stdout.take().unwrap()),
            program,
        };
        tool.ask(
            "initialize",
            &json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" }
            }),
        );
        tool.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        tool
    }

    fn call(&mut self, tool: &str, arguments: &Value) -> String {
        let answer = self.ask(
            "tools/call",
            &json!({ "name": tool, "arguments": arguments }),
        );
        let text = answer["result"]["content"][0]["text"].as_str();
        text.unwrap_or_else(|| panic!("{answer}")).to_owned()
    }

    fn ask(&mut self, method: &str, parameters: &Value) -> Value {
        self.send(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": parameters }));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.input, "{message}").unwrap();
    }
}

impl Drop for AiTool {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

/// As an AI tool on this PC can write it.
fn own_path(path: &str) -> String {
    path.replace('/', MAIN_SEPARATOR_STR)
}
