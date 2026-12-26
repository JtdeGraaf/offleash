mod repository;

use std::fs;
use std::path::Path;

use offleash_core::assets::{Asset, AssetFile, is_asset, read_asset};
use offleash_core::changes::{FileChange, read_changes};
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::version::Version;
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

const POINTER: &str = "version https://git-lfs.github.com/spec/v1\noid sha256:4d7a\nsize 123456\n";

#[test]
fn a_picture_is_shown_as_it_was_and_as_it_is_now() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    for (name, content) in [("changed.png", "\0one"), ("gone.png", "\0two")] {
        fs::write(folder.join(name), content).unwrap();
    }
    fs::write(folder.join("large.png"), POINTER).unwrap();
    commit(folder);
    run_git(folder, &["switch", "--quiet", "--create", "work"]);
    fs::write(folder.join("changed.png"), "\0other").unwrap();
    fs::remove_file(folder.join("gone.png")).unwrap();
    fs::write(folder.join("large.png"), "\0real").unwrap();
    fs::write(folder.join("new.svg"), "<svg/>").unwrap();

    let on_disk = read_all(folder, &Version::Worktree);
    commit(folder);
    let in_git = read_all(folder, &Version::of_branch(folder, "work").unwrap());

    let expected = [
        ("changed.png", picture("\0one"), picture("\0other")),
        ("gone.png", picture("\0two"), None),
        ("large.png", only_size(123_456), picture("\0real")),
        ("new.svg", None, picture("<svg/>")),
    ];
    let expected = expected.map(|(path, before, now)| (path.to_owned(), Asset { before, now }));
    assert_eq!(on_disk, expected);
    assert_eq!(in_git, expected);
}

#[test]
fn only_the_size_is_known_of_other_files_and_of_too_large_pictures() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join("sound.ogg"), "\0music").unwrap();
    fs::write(folder.join("huge.png"), "\0".repeat(50)).unwrap();
    fs::write(folder.join("code.rs"), "fn main() {}").unwrap();
    let mut settings = settings();
    settings.assets.largest_picture = 49;
    let changes = read_changes(folder, &Version::Worktree, "main", &settings).unwrap();

    let read = |path: &str| {
        let change = changes.iter().find(|change| change.path == path).unwrap();
        let is_asset = is_asset(change, &settings.assets);
        is_asset.then(|| read_asset(folder, &Version::Worktree, change, &settings.assets).unwrap())
    };

    let new = |now| Some(Asset { before: None, now });
    assert_eq!(read("sound.ogg"), new(only_size(6)));
    assert_eq!(read("huge.png"), new(only_size(50)));
    assert_eq!(read("code.rs"), None);
}

fn read_all(folder: &Path, version: &Version) -> Vec<(String, Asset)> {
    let settings = settings();
    let mut changes = read_changes(folder, version, "main", &settings).unwrap();
    changes.sort_by(|one, other| one.path.cmp(&other.path));
    let read = |change: FileChange| {
        let asset = read_asset(folder, version, &change, &settings.assets).unwrap();
        (change.path, asset)
    };
    changes.into_iter().map(read).collect()
}

fn picture(content: &str) -> Option<AssetFile> {
    Some(AssetFile {
        size: content.len() as u64,
        picture: Some(content.into()),
    })
}

fn only_size(size: u64) -> Option<AssetFile> {
    Some(AssetFile {
        size,
        picture: None,
    })
}

fn settings() -> Settings {
    let folder = TempDir::new().unwrap();
    SettingsFile::in_folder(folder.path()).read().unwrap()
}
