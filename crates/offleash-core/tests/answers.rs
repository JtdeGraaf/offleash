mod repository;

use offleash_core::answers::{PlaceMistake, find_place};
use offleash_core::comments::{About, CommentStore, NewAnswer, NewComment, WorktreeKey};
use tempfile::TempDir;

use repository::{link_folder, worktree_with_one_commit};

#[test]
fn every_answer_keeps_the_lines_it_is_about() {
    let (worktree, data) = (worktree_with_files(), TempDir::new().unwrap());
    let key = WorktreeKey::find(worktree.path()).unwrap();
    let mut store = CommentStore::open(data.path()).unwrap();
    let comment = NewComment {
        commit: "abc123",
        branch: None,
        about: &About::Everything,
        text: "Add a check",
        is_held: false,
    };
    store.add(&key, &comment).unwrap();
    let first = [find_place(worktree.path(), "src/Cart.java", 2).unwrap()];
    let second = [
        find_place(worktree.path(), "src/Cart.java", 3).unwrap(),
        find_place(worktree.path(), "src/Cart.java", 1).unwrap(),
    ];

    let answer = |text, places| NewAnswer {
        text,
        needs_user: false,
        places,
    };
    store.resolve(&key, 1, &answer("Added", &first)).unwrap();
    store.reply(1, "Also for zero", false).unwrap();
    let open = store.read(&key).unwrap().remove(0);
    store
        .resolve(&key, 1, &answer("Also added", &second))
        .unwrap();

    let answered = store.read(&key).unwrap().remove(0);
    assert_eq!(open.places, []);
    assert_eq!(answered.earlier[0].places, first);
    assert_eq!(answered.places, second);
}

#[test]
fn a_place_has_the_code_of_its_line() {
    let worktree = worktree_with_files();

    let place = find_place(worktree.path(), "src/Cart.java", 2).unwrap();

    assert_eq!((place.path.as_str(), place.line), ("src/Cart.java", 2));
    assert_eq!(place.code, "    int total;");
}

/// Code from somebody else can have a link to a folder with private files.
#[test]
fn a_file_behind_a_linked_folder_is_not_in_the_worktree() {
    let (worktree, elsewhere) = (worktree_with_files(), worktree_with_files());
    link_folder(
        &worktree.path().join("linked"),
        &elsewhere.path().join("src"),
    );

    let place = find_place(worktree.path(), "linked/Cart.java", 2);

    assert!(matches!(place, Err(PlaceMistake::NotInWorktree(_))));
}

#[test]
fn only_lines_of_the_worktree_can_be_a_place() {
    let worktree = worktree_with_files();
    let find = |file, line| find_place(worktree.path(), file, line);

    for file in [
        "src/Gone.java",
        "src",
        "../Cart.java",
        "src/../src/Cart.java",
        "/Cart.java",
        "",
    ] {
        let found = find(file, 1);
        assert!(
            matches!(found, Err(PlaceMistake::NotInWorktree(_))),
            "{file}"
        );
    }
    for line in [0, 4] {
        let found = find("src/Cart.java", line);
        let is_expected = |mistake| matches!(mistake, PlaceMistake::NoSuchLine { lines: 3, .. });
        assert!(found.is_err_and(is_expected), "{line}");
    }
}

fn worktree_with_files() -> TempDir {
    let worktree = worktree_with_one_commit();
    std::fs::create_dir(worktree.path().join("src")).unwrap();
    std::fs::write(
        worktree.path().join("src/Cart.java"),
        "class Cart {\n    int total;\n}\n",
    )
    .unwrap();
    worktree
}
