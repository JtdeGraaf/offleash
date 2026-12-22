mod repository;

use std::collections::HashSet;
use std::fs;

use offleash_core::files::{TreeRow, list_files, search_files, show_tree};

use repository::worktree_with_one_commit;

#[test]
fn lists_new_files_but_not_ignored_ones() {
    let worktree = worktree_with_one_commit();
    fs::write(worktree.path().join(".gitignore"), "*.log").unwrap();
    fs::write(worktree.path().join("new.txt"), "").unwrap();
    fs::write(worktree.path().join("debug.log"), "").unwrap();

    let files = list_files(worktree.path()).unwrap();

    assert_eq!(files, [".gitignore", "new.txt", "notes.txt"]);
}

#[test]
fn shows_what_is_in_open_folders_with_folders_first() {
    let open = |folders: &[&str]| -> HashSet<String> {
        folders.iter().map(|folder| (*folder).to_owned()).collect()
    };

    assert_eq!(
        shown(&show_tree(&files(), &open(&[]))),
        ["> src", "README.md", "a.txt"]
    );
    assert_eq!(
        shown(&show_tree(&files(), &open(&["src", "src/page"]))),
        [
            "v src",
            "  > page-old",
            "  v page",
            "    Page.java",
            "    PageTest.java",
            "  Main.java",
            "README.md",
            "a.txt",
        ]
    );
}

#[test]
fn a_search_needs_every_word_and_prefers_the_file_name() {
    let found = |search| -> Vec<String> {
        let rows = search_files(&files(), search);
        rows.into_iter().map(|row| row.path).collect()
    };

    assert_eq!(found("PAGE test"), ["src/page/PageTest.java"]);
    assert_eq!(
        found("page"),
        [
            "src/page/Page.java",
            "src/page/PageTest.java",
            "src/page-old/Old.java"
        ]
    );
}

fn files() -> Vec<String> {
    let mut files = [
        "README.md",
        "a.txt",
        "src/Main.java",
        "src/page-old/Old.java",
        "src/page/Page.java",
        "src/page/PageTest.java",
    ]
    .map(str::to_owned)
    .to_vec();
    files.sort();
    files
}

fn shown(rows: &[TreeRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let sign = match row.is_open {
                Some(true) => "v ",
                Some(false) => "> ",
                None => "",
            };
            format!("{}{sign}{}", "  ".repeat(row.depth), row.name)
        })
        .collect()
}
