use std::path::PathBuf;

use offleash_core::window::{WindowRequest, WindowRequests, claim_window};
use tempfile::TempDir;

#[test]
fn only_one_program_has_the_window() {
    let data = TempDir::new().unwrap();

    let lock = claim_window(data.path()).unwrap();
    assert!(lock.is_some());
    assert!(claim_window(data.path()).unwrap().is_none());

    drop(lock);
    assert!(claim_window(data.path()).unwrap().is_some());
}

#[test]
fn the_window_gets_the_latest_request_once() {
    let data = TempDir::new().unwrap();
    let window = WindowRequests::open(data.path()).unwrap();
    let tool = WindowRequests::open(data.path()).unwrap();
    let before = window.version().unwrap();
    let latest = WindowRequest {
        worktree: Some(PathBuf::from("C:/work")),
        base: Some("main".to_owned()),
        path: Some("src/Page.java".to_owned()),
        line: Some(12),
    };

    tool.ask(&WindowRequest::default()).unwrap();
    tool.ask(&latest).unwrap();

    assert_ne!(window.version().unwrap(), before);
    assert_eq!(window.take().unwrap(), Some(latest));
    assert_eq!(window.take().unwrap(), None);
}
