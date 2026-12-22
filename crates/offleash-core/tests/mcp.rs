mod repository;

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};

use offleash_core::comments::{CommentPlace, CommentStore, Side, WorktreeKey};
use offleash_core::mcp::start_server;
use serde_json::{Value, json};
use tempfile::TempDir;

use repository::worktree_with_one_commit;

#[test]
fn an_ai_tool_reads_and_resolves_comments() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let store = CommentStore::open(data.path()).unwrap();
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let place = CommentPlace {
        path: "notes.txt".to_owned(),
        side: Side::Old,
        line: 1,
        code: "first".to_owned(),
    };
    store.add(&key, "abc123", &place, "Keep this").unwrap();
    let address = start_server(0, data.path()).unwrap();
    let folder = worktree.path();

    assert_eq!(
        call(address, "get_comments", &json!({ "folder": folder })),
        "Comment 1 on notes.txt:1 (a removed line)\nCode: first\nThe user says: Keep this\n\n"
    );
    let handled = json!({ "folder": folder, "id": 1, "answer": "Put it back" });
    assert_eq!(
        call(address, "resolve_comment", &handled),
        "Comment 1 is marked as handled."
    );
    assert_eq!(
        call(address, "resolve_comment", &handled),
        "there is no open comment 1 in this worktree"
    );
    assert_eq!(
        store.read(&key).unwrap()[0].answer.as_deref(),
        Some("Put it back")
    );
}

#[test]
fn websites_are_refused() {
    let data = TempDir::new().unwrap();
    let address = start_server(0, data.path()).unwrap();
    let own_host = format!("Host: {address}\r\n");
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });

    assert_eq!(post(address, &own_host, &list).0, 200);
    for headers in [
        format!("{own_host}Origin: https://example.com\r\n"),
        format!("{own_host}Origin: http://{address}\r\n"),
        format!("{own_host}Origin: null\r\n"),
        "Host: example.com\r\n".to_owned(),
    ] {
        assert_eq!(post(address, &headers, &list).0, 403, "{headers}");
    }
}

fn call(address: SocketAddr, tool: &str, arguments: &Value) -> String {
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": tool, "arguments": arguments }
    });
    let (status, body) = post(address, &format!("Host: {address}\r\n"), &request);
    assert_eq!(status, 200, "{body}");
    let answer: Value = serde_json::from_str(&body).unwrap();
    answer["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn post(address: SocketAddr, headers: &str, body: &Value) -> (u16, String) {
    let body = body.to_string();
    let mut stream = TcpStream::connect(address).unwrap();
    write!(
        stream,
        "POST /mcp HTTP/1.1\r\n{headers}Connection: close\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer.split(' ').nth(1).unwrap().parse().unwrap();
    let (_, body) = answer.split_once("\r\n\r\n").unwrap();
    (status, body.to_owned())
}
