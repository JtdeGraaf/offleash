mod repository;

use std::fs;

use offleash_core::search::{SearchedText, search_all_files};
use offleash_core::version::Version;

use repository::{commit, run_git, worktree_with_one_commit};

#[test]
fn searches_every_file_of_the_version() {
    let worktree = worktree_with_one_commit();
    let root = worktree.path();
    fs::write(root.join("a.rs"), "fn pay() {}\n\n    pay();\n").unwrap();
    fs::write(root.join("picture.bin"), b"pay\0").unwrap();
    commit(root);
    run_git(root, &["branch", "before"]);
    fs::write(root.join("b.rs"), "// Pay later\n").unwrap();
    let before = Version::of_branch(root, "before").unwrap();
    let search = |version: &Version, most| -> Vec<(String, usize, String)> {
        let text = SearchedText::new("pay").unwrap();
        let found = search_all_files(root, version, &text, most).unwrap();
        let lines = found.into_iter();
        lines
            .map(|line| (line.place.path, line.place.line, line.code))
            .collect()
    };
    let line = |path: &str, line, code: &str| (path.to_owned(), line, code.to_owned());

    let committed = [line("a.rs", 1, "fn pay() {}"), line("a.rs", 3, "pay();")];
    assert_eq!(search(&before, 9), committed);
    assert_eq!(search(&Version::Worktree, 2), committed);
    let all = search(&Version::Worktree, 9);
    assert_eq!(all[..2], committed);
    assert_eq!(all[2..], [line("b.rs", 1, "// Pay later")]);
}
