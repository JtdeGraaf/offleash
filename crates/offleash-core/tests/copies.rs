mod repository;

use std::fs;
use std::path::Path;

use globset::{Glob, GlobSet, GlobSetBuilder};
use offleash_core::rendering::copies::{Copy, CopyError, Part};
use offleash_core::version::Version;
use tempfile::TempDir;

use repository::{commit, run_git_with_input, worktree_with_one_commit};

#[test]
fn a_copy_has_the_wanted_files_of_that_version_and_follows_the_worktree() {
    let worktree = worktree_with_one_commit();
    let (root, folder) = (worktree.path(), TempDir::new().unwrap());
    write(root, "game/shop.tscn", "old");
    write(root, "game/art/car.png", "car");
    write(root, "game/shop.gd", "script");
    commit(root);
    write(root, "game/shop.tscn", "new shop");
    write(root, "game/new.tscn", "new");
    fs::remove_file(root.join("game/art/car.png")).unwrap();
    let scripts = scripts();
    let part = part("game", &scripts);

    let mut before = Copy::new(folder.path().join("before"));
    let version = Version::of_branch(root, "main").unwrap();
    assert!(before.update(root, &version, part).unwrap());
    assert!(!before.update(root, &version, part).unwrap());
    let mut now = Copy::new(folder.path().join("now"));
    assert!(now.update(root, &Version::Worktree, part).unwrap());

    assert_eq!(
        read_all(&before),
        ["game/art/car.png: car", "game/shop.tscn: old"]
    );
    assert_eq!(
        read_all(&now),
        ["game/new.tscn: new", "game/shop.tscn: new shop"]
    );

    fs::remove_file(root.join("game/new.tscn")).unwrap();
    write(root, "game/shop.tscn", "newest shop");
    assert!(now.update(root, &Version::Worktree, part).unwrap());
    assert_eq!(read_all(&now), ["game/shop.tscn: newest shop"]);
}

#[test]
fn a_copy_can_move_to_another_commit() {
    let worktree = worktree_with_one_commit();
    let (root, folder) = (worktree.path(), TempDir::new().unwrap());
    let mut copy = Copy::new(folder.path().to_owned());
    let all = GlobSet::empty();
    for text in ["one", "two"] {
        // Just as long as the one before it.
        write(root, "notes.txt", text);
        commit(root);
        let version = Version::of_branch(root, "main").unwrap();
        assert!(copy.update(root, &version, part("", &all)).unwrap());

        assert_eq!(read_all(&copy), [format!("notes.txt: {text}")]);
    }
}

#[test]
fn packages_stay_when_a_folder_is_used_again() {
    let folder = TempDir::new().unwrap();
    write(folder.path(), "app/old.js", "old");
    write(folder.path(), "app/node_modules/react/index.js", "react");

    let kept = ["node_modules".to_owned()];
    let copy = Copy::in_used_folder(folder.path().to_owned(), &kept).unwrap();

    assert_eq!(read_all(&copy), ["app/node_modules/react/index.js: react"]);
}

#[test]
fn too_much_is_not_copied() {
    let worktree = worktree_with_one_commit();
    let (root, folder) = (worktree.path(), TempDir::new().unwrap());
    let scripts = scripts();
    let part = Part {
        largest: 4,
        ..part("", &scripts)
    };

    for version in [Version::Worktree, Version::of_branch(root, "main").unwrap()] {
        let mut copy = Copy::new(folder.path().to_owned());
        let copied = copy.update(root, &version, part);

        assert!(matches!(copied, Err(CopyError::TooLarge(5))), "{copied:?}");
        assert_eq!(read_all(&copy), [""; 0]);
    }
}

#[test]
fn links_are_left_out() {
    let worktree = worktree_with_one_commit();
    let (root, folder) = (worktree.path(), TempDir::new().unwrap());
    let place = run_git_with_input(root, &["hash-object", "-w", "--stdin"], "../secret");
    let listing = format!("120000 blob {place}\tlink.txt\n100644 blob {place}\tfile.txt\n");
    let tree = run_git_with_input(root, &["mktree"], listing);
    let commit = run_git_with_input(root, &["commit-tree", &tree, "-m", "link"], "");
    let version = Version::Branch {
        name: "link".to_owned(),
        commit,
    };

    let mut copy = Copy::new(folder.path().to_owned());
    copy.update(root, &version, part("", &GlobSet::empty()))
        .unwrap();

    assert_eq!(read_all(&copy), ["file.txt: ../secret"]);
}

fn part<'a>(folder: &'a str, leave_out: &'a GlobSet) -> Part<'a> {
    Part {
        folder,
        leave_out,
        largest: 1000,
    }
}

fn scripts() -> GlobSet {
    let mut patterns = GlobSetBuilder::new();
    patterns.add(Glob::new("*.gd").unwrap());
    patterns.build().unwrap()
}

fn write(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

/// Such as `folder/file: content`.
fn read_all(copy: &Copy) -> Vec<String> {
    let mut files = Vec::new();
    let mut folders = vec![copy.folder().to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let shown = path.strip_prefix(copy.folder()).unwrap().to_string_lossy();
            let text = fs::read_to_string(&path).unwrap();
            files.push(format!("{}: {text}", shown.replace('\\', "/")));
        }
    }
    files.sort();
    files
}
