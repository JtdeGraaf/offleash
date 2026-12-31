//! Asks a program that only looks like the one of the host.

mod repository;

use std::path::Path;
use std::process::Command;
use std::{env, fs};

use offleash_core::comments::{About, WorktreeKey};
use offleash_core::discussions::Discussions;
use offleash_core::pull_requests::{
    ChecksState, Code, Group, PullRequestStatus, read_pull_requests, read_reviewed,
};
use offleash_core::settings::SettingsFile;
use serde_json::{Value, json};
use tempfile::TempDir;

use repository::{commit, run_git, run_git_with_input, worktree_with_one_commit};

/// Answers with a file, and keeps what it was asked.
fn write_program(folder: &Path) {
    #[cfg(windows)]
    let (name, script) = (
        "twg.cmd",
        "@echo off\r\necho %*>>\"%~dp0asked.txt\"\r\nif \"%1\"==\"user\" (type \"%~dp0user.json\") else (type \"%~dp0%3-%5.json\")\r\n",
    );
    #[cfg(unix)]
    let (name, script) = (
        "twg",
        "#!/bin/sh\nhere=$(dirname \"$0\")\necho \"$*\" >> \"$here/asked.txt\"\nif [ \"$1\" = user ]; then cat \"$here/user.json\"; else cat \"$here/$3-$5.json\"; fi\n",
    );
    fs::write(folder.join(name), script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let everyone = fs::Permissions::from_mode(0o755);
        fs::set_permissions(folder.join(name), everyone).unwrap();
    }
}

fn pull_request(commit: &str, more: Value) -> Value {
    let repository = json!({ "full_name": "shop/web" });
    let mut one = json!({
        "id": 7, "title": "Add login", "description": "Why ![it](https://a/1.png)", "state": "OPEN",
        "draft": false, "author": { "display_name": "Sam", "account_id": "sam" },
        "updated_on": "2026-01-03T10:00:00+00:00", "comment_count": 1,
        "source": {
            "branch": { "name": "login" }, "commit": { "hash": &commit[..12] },
            "repository": repository
        },
        "destination": { "branch": { "name": "main" }, "commit": null, "repository": repository },
        "links": { "html": { "href": "https://bitbucket.org/shop/web/pull-requests/7" } }
    });
    one.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    one
}

const FOLDER: &str = "OFFLEASH_TEST_PROGRAMS";

#[test]
fn a_host_that_tells_less_gives_the_same_list_and_page() {
    match env::var_os(FOLDER) {
        Some(programs) => ask_about_the_shop(Path::new(&programs)),
        None => run_again_with_program(),
    }
}

/// Programs are found on the `PATH`, and only a new process can have another one.
fn run_again_with_program() {
    let programs = TempDir::new().unwrap();
    write_program(programs.path());
    let others = env::var_os("PATH").unwrap();
    let folders = [programs.path().to_owned()].into_iter();
    let folders = folders.chain(env::split_paths(&others));
    let status = Command::new(env::current_exe().unwrap())
        .env("PATH", env::join_paths(folders).unwrap())
        .env(FOLDER, programs.path())
        .status();
    assert!(status.unwrap().success());
}

fn write_answers(programs: &Path, head: &str) {
    let answer = |name: &str, answer: Value| {
        fs::write(programs.join(name), answer.to_string()).unwrap();
    };
    answer("user.json", json!({ "accountId": "kim" }));
    answer("query-OPEN.json", json!([pull_request(head, json!({}))]));
    answer("query-MERGED.json", json!([]));
    let details = json!({
        "participants": [{
            "user": { "display_name": "Kim", "account_id": "kim" },
            "role": "REVIEWER", "approved": false, "state": null
        }],
        "_statuses": [{ "key": "ci", "name": "Build", "state": "FAILED", "url": "https://a/ci" }]
    });
    answer("get---statuses.json", pull_request(head, details));
    let comment = |id: u64, inline: Value| {
        json!({
            "id": id, "content": { "raw": "Why?" }, "user": { "display_name": "Alex" },
            "created_on": "2026-01-03T10:00:00+00:00", "inline": inline,
            "links": { "html": { "href": format!("https://bitbucket.org/{id}") } }
        })
    };
    let on_line = json!({ "path": "login.js", "from": null, "to": 2 });
    let on_missing_line = json!({ "path": "login.js", "from": null, "to": 20 });
    let comments = [on_line, on_missing_line, Value::Null];
    let comments = (1..).zip(comments).map(|(id, inline)| comment(id, inline));
    answer("comment-7.json", comments.collect());
}

fn ask_about_the_shop(programs: &Path) {
    let data = TempDir::new().unwrap();
    let shop = worktree_with_one_commit();
    let address = "git@bitbucket.org:shop/web.git";
    run_git(shop.path(), &["remote", "add", "origin", address]);
    run_git(shop.path(), &["switch", "--quiet", "-c", "login"]);
    fs::write(shop.path().join("login.js"), "one\ntwo\n").unwrap();
    commit(shop.path());
    let head = run_git_with_input(shop.path(), &["rev-parse", "HEAD"], "");
    write_answers(programs, &head);
    let settings = SettingsFile::in_folder(data.path()).read().unwrap();

    let list = read_pull_requests(shop.path(), &settings, &[]);
    let list = list.unwrap().unwrap();
    let again = read_pull_requests(shop.path(), &settings, &list.open);
    assert_eq!(again.unwrap().unwrap(), list);
    let code = Code {
        folder: shop.path().to_owned(),
        branch: Some("login".to_owned()),
    };
    let page = read_reviewed(&code, false, data.path(), &settings);
    let page = page.unwrap().unwrap();

    assert_eq!(list.open[0].group, Group::NeedsMyReview);
    assert_eq!(list.open[0].pull_request.checks, ChecksState::Failed);
    let status = list.by_branch["login"].status;
    assert_eq!(status, PullRequestStatus::ChecksFailed);
    assert_eq!(page.description, "Why [it](https://a/1.png)");
    assert_eq!(page.failed_checks[0].name, "Build");
    assert!(!page.has_newer_commits && !page.can_catch_up);
    let worktree = WorktreeKey::find(shop.path()).unwrap();
    let saved = Discussions::open(data.path()).unwrap();
    let saved = saved.read(&worktree, Some("login")).unwrap();
    let About::Lines(place) = &saved[0].about else {
        panic!("{:?}", saved[0].about);
    };
    assert_eq!((place.line, place.code.as_str()), (2, "two"));
    assert_eq!(saved[1].about, About::File("login.js".to_owned()));
    assert_eq!(saved[2].about, About::Everything);
    let asked = fs::read_to_string(programs.join("asked.txt")).unwrap();
    let details = asked.lines().filter(|line| line.contains(" get 7 "));
    // Once for the list, not for the same list again, and once for the page.
    assert_eq!(details.count(), 2, "{asked}");
    let expected = "bitbucket pull-requests query --state OPEN --limit 50 --repo shop/web --output json --output-summary none";
    assert!(asked.contains(expected), "{asked}");
}
