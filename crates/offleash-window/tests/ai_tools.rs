//! Runs the real program the way an AI tool does.

#[path = "../../offleash-core/tests/repository/mod.rs"]
mod repository;

use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use offleash_core::comments::{CommentPlace, CommentStore, NewComment, Side, WorktreeKey};
use offleash_core::settings::SettingsFile;
use offleash_core::window::{WindowRequest, WindowRequests, claim_window};
use serde_json::{Value, json};
use tempfile::TempDir;

use repository::{run_git, worktree_with_one_commit};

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
    let handled = json!({ "folder": folder, "id": 1, "answer": "Put it back" });
    assert_eq!(
        tool.call("resolve_comment", &handled),
        "Comment 1 is marked as handled."
    );
    assert_eq!(
        tool.call("resolve_comment", &handled),
        "there is no open comment 1 in this worktree"
    );

    let store = CommentStore::open(data.path()).unwrap();
    let answer = store.read(&key).unwrap().remove(0).answer;
    assert_eq!(answer.as_deref(), Some("Put it back"));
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

    let shown = json!({ "folder": path, "file": "src\\Page.java", "line": 3 });
    assert_eq!(
        tool.call("open_review", &shown),
        format!("Offleash shows {listed_path}.")
    );
    let requests = WindowRequests::open(data.path()).unwrap();
    assert_eq!(
        requests.take().unwrap(),
        Some(WindowRequest {
            worktree: Some(listed_path.into()),
            base: None,
            path: Some("src/Page.java".to_owned()),
            line: Some(3),
        })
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
            &arrange(&["src\\Store.java", "src/Page.java"])
        ),
        "Groups saved: 1. Changed files that are not in them: 1."
    );
    let arranged = "1. (settings)\n   notes.txt\n2. Pages first (arranged by an AI tool)\n   Look at the name\n   src/Store.java\n   src/Page.java\n";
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
fn a_folder_without_git_can_not_be_shown() {
    let (folder, data) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let _lock = claim_window(data.path()).unwrap().unwrap();
    let mut tool = AiTool::start(data.path());

    let answer = tool.call("open_review", &json!({ "folder": folder.path() }));

    assert!(answer.starts_with("git failed: "), "{answer}");
    let requests = WindowRequests::open(data.path()).unwrap();
    assert_eq!(requests.take().unwrap(), None);
}

#[test]
fn the_hook_hands_over_a_comment_and_reports_its_own_mistakes() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    add_comment(worktree.path(), data.path(), "Keep this");
    let input = json!({ "cwd": worktree.path(), "hook_event_name": "Stop" }).to_string();

    let (is_ok, answer) = run_hook(data.path(), &input);
    assert!(is_ok && answer.contains("Keep this"), "{answer}");
    assert_eq!(run_hook(data.path(), &input), (true, String::new()));
    assert_eq!(run_hook(data.path(), "no json"), (false, String::new()));
}

fn add_comment(folder: &Path, data: &Path, text: &str) -> WorktreeKey {
    let key = WorktreeKey::find(folder).unwrap();
    let place = CommentPlace {
        path: "notes.txt".to_owned(),
        side: Side::Old,
        line: 1,
        lines_above: 0,
        code: "first".to_owned(),
    };
    let store = CommentStore::open(data).unwrap();
    let comment = NewComment {
        commit: "abc123",
        branch: None,
        place: &place,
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
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    program
}

fn run_hook(data: &Path, input: &str) -> (bool, String) {
    let mut hook = offleash(data, "hook").spawn().unwrap();
    let mut stdin = hook.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let output = hook.wait_with_output().unwrap();
    (
        output.status.success(),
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
