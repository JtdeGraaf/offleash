mod repository;

use offleash_core::changes::FileChange;
use offleash_core::commented::{CommentedChanges, CommentedStore};
use offleash_core::comments::WorktreeKey;
use tempfile::TempDir;

use repository::worktree_with_one_commit;

const PATCH: &str = "+++ b/a.txt\n@@ -1,2 +1,2 @@\n one\n-two\n+three\n";

#[test]
fn only_what_is_new_since_the_comment_is_left() {
    let commented = CommentedChanges::new(&[change("a.txt", PATCH)]);
    let since = |path: &str, patch: &str| commented.since(&change(path, patch), 9);

    assert_eq!(since("a.txt", PATCH), None);
    // The base has other code now, but the file is the same.
    let other_base = PATCH.replace("-two", "-2");
    assert_eq!(since("a.txt", &other_base), None);
    let fixed = since("a.txt", &PATCH.replace("+three", "+four")).unwrap();
    assert_eq!(
        fixed.patch,
        "--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n one\n-three\n+four\n"
    );
    // A new file, and one of which a part is left out.
    assert_eq!(since("b.txt", PATCH), Some(change("b.txt", PATCH)));
    let part = PATCH.replace("-1,2 +1,2", "-8,2 +8,2");
    assert_eq!(since("a.txt", &part), Some(change("a.txt", &part)));
}

#[test]
fn a_later_comment_takes_the_place_of_the_earlier_one() {
    let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let open = |branch| {
        let key = WorktreeKey::find(worktree.path()).unwrap();
        CommentedStore::open(data.path(), key, Some(branch), "main").unwrap()
    };
    assert_eq!(open("first").read().unwrap(), None);

    let earlier = CommentedChanges::new(&[change("a.txt", PATCH), change("b.txt", PATCH)]);
    open("first").save(&earlier).unwrap();
    assert_eq!(open("first").read().unwrap(), Some(earlier));

    let later = CommentedChanges::new(&[change("a.txt", PATCH)]);
    open("first").save(&later).unwrap();
    assert_eq!(open("first").read().unwrap(), Some(later));
    assert_eq!(open("second").read().unwrap(), None);
}

fn change(path: &str, patch: &str) -> FileChange {
    FileChange {
        path: path.to_owned(),
        patch: patch.to_owned(),
        changed_at: None,
        is_generated: false,
    }
}
