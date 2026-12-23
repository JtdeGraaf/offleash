mod repository;

use std::fs;
use std::time::{Duration, SystemTime};

use offleash_core::comments::{CommentPlace, Side, WorktreeKey};
use offleash_core::discussions::{About, Discussion, Discussions, Message, read_discussions};
use tempfile::TempDir;

use repository::worktree_with_one_commit;

#[test]
fn a_file_with_discussions_is_read() {
    let written = r#"
        {"file": "a.rs", "side": "old", "line": 7, "first_line": 5, "code": "\tcode", "is_resolved": true,
         "messages": [{"author": "kim", "text": "Why?", "link": "https://a/1", "written_at": 60},
                      {"author": "sam", "text": "Because", "link": "https://a/2", "written_at": 61}]}
        {"file": "a.rs", "side": "new", "line": null, "first_line": null, "code": "gone", "is_resolved": false,
         "messages": [{"author": "kim", "text": "Old", "link": "https://a/3", "written_at": 60}]}
        {"is_resolved": false, "messages": [{"author": "kim", "text": "Nice", "link": "https://a/4", "written_at": 60}]}
    "#;

    let lines = About::Lines(CommentPlace {
        path: "a.rs".to_owned(),
        side: Side::Old,
        line: 7,
        lines_above: 2,
        code: "\tcode".to_owned(),
    });
    let expected = [
        Discussion {
            about: lines,
            is_resolved: true,
            messages: vec![
                message("kim", "Why?", "https://a/1", 60),
                message("sam", "Because", "https://a/2", 61),
            ],
        },
        Discussion {
            about: About::File("a.rs".to_owned()),
            is_resolved: false,
            messages: vec![message("kim", "Old", "https://a/3", 60)],
        },
        about_all("Nice", "https://a/4"),
    ];
    assert_eq!(read(written), Ok(expected.to_vec()));
    assert_eq!(read(""), Ok(Vec::new()));
}

#[test]
fn a_file_with_a_mistake_is_refused() {
    let good = r#"{"is_resolved": false,
                   "messages": [{"author": "a", "text": "b", "link": "https://a", "written_at": 1}]}"#;
    let mistake = |second: &str| read(&format!("{good}\n{second}")).unwrap_err();

    assert_eq!(
        mistake(r#"{"is_resolved": false, "messages": []}"#),
        "discussion 2 has no messages"
    );
    assert_eq!(
        mistake(r#"{"file": "a", "line": 3, "is_resolved": false, "messages": []}"#),
        "discussion 2 has a line, so it needs a file, a side and the code of that line"
    );
    assert_eq!(
        mistake(&good.replace("https://a", "file:///a.exe")),
        "file:///a.exe in discussion 2 is not a link that starts with https://"
    );
    assert!(mistake("{}").starts_with("discussion 2 is not understood: missing field"));
}

#[test]
fn saved_discussions_take_the_place_of_earlier_ones_of_the_same_branch() {
    let (worktree, other) = (worktree_with_one_commit(), worktree_with_one_commit());
    let data = TempDir::new().unwrap();
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let other_key = WorktreeKey::find(other.path()).unwrap();
    let mut discussions = Discussions::open(data.path()).unwrap();
    let first = [about_all("First", "https://a/1")];
    let about_lines = Discussion {
        about: About::Lines(CommentPlace {
            path: "a.rs".to_owned(),
            side: Side::New,
            line: 9,
            lines_above: 1,
            code: "code".to_owned(),
        }),
        is_resolved: true,
        messages: vec![
            message("kim", "Why?", "https://a/2", 60),
            message("sam", "Because", "https://a/3", 61),
        ],
    };
    let about_file = Discussion {
        about: About::File("a.rs".to_owned()),
        ..about_all("Old", "https://a/4")
    };
    let second = [about_lines, about_file, about_all("Nice", "https://a/5")];

    for (key, branch) in [(&key, None), (&key, Some("login")), (&other_key, None)] {
        discussions.save(key, branch, &first).unwrap();
    }
    discussions.save(&key, None, &second).unwrap();

    let read = |key, branch| discussions.read(key, branch).unwrap();
    assert_eq!(read(&key, None), second);
    assert_eq!(read(&key, Some("login")), first);
    assert_eq!(read(&key, Some("other")), []);
    assert_eq!(read(&other_key, None), first);
}

fn read(written: &str) -> Result<Vec<Discussion>, String> {
    let folder = TempDir::new().unwrap();
    let file = folder.path().join("discussions.json");
    fs::write(&file, written).unwrap();
    read_discussions(&file).map_err(|mistake| mistake.to_string())
}

fn about_all(text: &str, link: &str) -> Discussion {
    Discussion {
        about: About::PullRequest,
        is_resolved: false,
        messages: vec![message("kim", text, link, 60)],
    }
}

fn message(author: &str, text: &str, link: &str, seconds: u64) -> Message {
    Message {
        author: author.to_owned(),
        text: text.to_owned(),
        link: link.to_owned(),
        written_at: SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
    }
}
