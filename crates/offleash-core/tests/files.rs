mod repository;

use std::collections::HashSet;
use std::fs;

use offleash_core::files::{
    FolderRow, TreeRow, list_files, put_in_folders, search_files, show_tree,
};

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

#[test]
fn files_in_folders_keep_the_order_to_read_them() {
    let files = [
        "src/shop/orders/Page.java",
        "README.md",
        "src/shop/Dates.java",
        "web/app/list/list.ts",
        "src/shop/orders/PageTest.java",
        "web/app/list/list.css",
    ];
    let rows = |closed: &[&str]| -> Vec<String> {
        let closed = closed.iter().map(|&folder| folder.to_owned()).collect();
        let rows = put_in_folders(&files, &closed).into_iter();
        rows.map(|row| match row {
            FolderRow::Folder {
                name,
                depth,
                is_open,
                ..
            } => {
                let mark = if is_open { "-" } else { "+" };
                format!("{}{mark}{name}", " ".repeat(depth))
            }
            FolderRow::File { file, depth } => format!("{}{file}", " ".repeat(depth)),
        })
        .collect()
    };

    assert_eq!(
        rows(&[]),
        [
            "-src/shop",
            " -orders",
            "  0",
            "  4",
            " 2",
            "1",
            "-web/app/list",
            " 3",
            " 5"
        ]
    );
    assert_eq!(
        rows(&["src/shop/orders", "web/app/list"]),
        ["-src/shop", " +orders", " 2", "1", "+web/app/list"]
    );
}
