mod repository;

use offleash_core::arrangement::{
    ArrangedGroup, ArrangementMistake, Arrangements, check_arrangement, count_without_group,
};
use offleash_core::changes::FileChange;
use offleash_core::comments::WorktreeKey;
use tempfile::TempDir;

use repository::worktree_with_one_commit;

#[test]
fn saved_groups_keep_their_order_and_take_the_place_of_earlier_ones() {
    let (worktree, other) = (worktree_with_one_commit(), worktree_with_one_commit());
    let data = TempDir::new().unwrap();
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let other_key = WorktreeKey::find(other.path()).unwrap();
    let mut arrangements = Arrangements::open(data.path()).unwrap();
    assert_eq!(arrangements.read(&key, Some("work")).unwrap(), []);

    let first = [group("Old", &["a", "b", "c"])];
    let noted = ArrangedGroup {
        note: Some("Look at c".to_owned()),
        ..group("Twin", &["c", "a"])
    };
    let second = [noted, group("Twin", &["b"])];
    arrangements.save(&other_key, None, &first).unwrap();
    arrangements.save(&key, Some("work"), &first).unwrap();
    arrangements.save(&key, Some("work"), &second).unwrap();

    let mut arrangements = Arrangements::open(data.path()).unwrap();
    assert_eq!(arrangements.read(&key, Some("work")).unwrap(), second);
    arrangements.save(&key, Some("work"), &[]).unwrap();
    assert_eq!(arrangements.read(&key, Some("work")).unwrap(), []);
    assert_eq!(arrangements.read(&other_key, None).unwrap(), first);
    arrangements.save(&key, None, &first).unwrap();
    assert_eq!(arrangements.read(&key, None).unwrap(), first);
    assert_eq!(arrangements.read(&key, Some("work")).unwrap(), []);
}

#[test]
fn groups_with_a_mistake_are_refused() {
    let changes = ["a", "b"].map(changed);
    let check = |groups: &[ArrangedGroup]| check_arrangement(groups, &changes);
    let names = |paths: &[&str]| paths.iter().map(|path| (*path).to_owned()).collect();

    assert_eq!(check(&[group("One", &["b"]), group("Two", &["a"])]), Ok(()));
    assert_eq!(check(&[]), Ok(()));
    assert_eq!(
        check(&[group("One", &["a"]), group("", &["b"])]),
        Err(ArrangementMistake::NoTitle(2))
    );
    assert_eq!(
        check(&[group("One", &[])]),
        Err(ArrangementMistake::NoFiles("One".to_owned()))
    );
    assert_eq!(
        check(&[group("One", &["a", "x", "y"])]),
        Err(ArrangementMistake::NotChanged(names(&["x", "y"])))
    );
    assert_eq!(
        check(&[group("One", &["a", "b"]), group("Two", &["a"])]),
        Err(ArrangementMistake::Repeated(names(&["a"])))
    );
}

#[test]
fn only_files_without_a_group_still_need_an_explanation() {
    let mut changes = ["a", "b", "c", "yarn.lock"].map(changed);
    changes[3].is_generated = true;

    assert_eq!(count_without_group(&changes, &[]), 3);
    let groups = [group("One", &["a"]), group("Two", &["c", "gone"])];
    assert_eq!(count_without_group(&changes, &groups), 1);
}

fn changed(path: &str) -> FileChange {
    FileChange {
        path: path.to_owned(),
        patch: String::new(),
        changed_at: None,
        is_generated: false,
    }
}

fn group(title: &str, paths: &[&str]) -> ArrangedGroup {
    ArrangedGroup {
        title: title.to_owned(),
        note: None,
        paths: paths.iter().map(|path| (*path).to_owned()).collect(),
    }
}
