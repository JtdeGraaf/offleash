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
fn the_window_gets_every_request_once_and_in_order() {
    let data = TempDir::new().unwrap();
    let window = WindowRequests::open(data.path()).unwrap();
    let tool = WindowRequests::open(data.path()).unwrap();
    let before = window.version().unwrap();
    let first = WindowRequest {
        worktree: Some(PathBuf::from("C:/work")),
        base: Some("main".to_owned()),
        path: Some("src/Page.java".to_owned()),
        line: Some(12),
        together: vec![PathBuf::from("C:/web"), PathBuf::from("C:/shop-db")],
    };

    let second = WindowRequest {
        worktree: Some(PathBuf::from("C:/other")),
        ..Default::default()
    };

    for request in [&first, &second, &WindowRequest::default()] {
        tool.ask(request).unwrap();
    }

    assert_ne!(window.version().unwrap(), before);
    assert_eq!(
        window.take().unwrap(),
        [first, second, WindowRequest::default()]
    );
    assert_eq!(window.take().unwrap(), []);
}
