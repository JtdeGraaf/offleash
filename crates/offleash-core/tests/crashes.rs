use std::{fs, thread};

use offleash_core::crashes::{find_new_crash, keep_crashes, mark_crash_as_told};
use offleash_core::updates::current_version;
use tempfile::TempDir;

#[test]
fn a_crash_leaves_a_file_until_the_user_was_told() {
    let data = TempDir::new().unwrap();
    keep_crashes(data.path());
    assert_eq!(find_new_crash(data.path()), None);

    let crashed = thread::spawn(|| panic!("the shelf broke")).join();

    assert!(crashed.is_err());
    let text = fs::read_to_string(find_new_crash(data.path()).unwrap()).unwrap();
    assert!(text.contains("the shelf broke"), "{text}");
    assert!(text.contains("crashes.rs"), "{text}");
    assert!(text.starts_with(&format!("Offleash {}", current_version())));

    let told = mark_crash_as_told(data.path()).unwrap();
    assert_eq!(fs::read_to_string(told).unwrap(), text);
    assert_eq!(find_new_crash(data.path()), None);
}
