mod repository;

use std::fs;
use std::path::Path;

use offleash_core::comments::{CommentStore, WorktreeKey};
use offleash_core::settings::SettingsFile;
use offleash_core::trust::{Trust, find_repository, find_trust};
use offleash_core::version::{Compared, Version};
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

#[test]
fn trust_counts_for_every_worktree_of_the_repository_and_for_no_other() {
    let (shop, other, data) = (work_of("test"), work_of("test"), TempDir::new().unwrap());
    let beside = data.path().join("beside");
    let branch = ["worktree", "add", "--quiet", "-b", "more"];
    run_git(
        shop.path(),
        &[&branch[..], &[beside.to_str().unwrap()]].concat(),
    );
    let settings = SettingsFile::in_folder(data.path());
    assert_eq!(read_trust(shop.path(), &data), Trust::NotGiven);

    let repository = find_repository(&beside).unwrap();
    settings.trust_repository(&repository).unwrap();
    settings.trust_repository(&repository).unwrap();

    let trusted = settings.read().unwrap().rendering.trusted_repositories;
    assert_eq!(trusted.len(), 1);
    assert!(!trusted[0].ends_with(".git"));
    assert_eq!(read_trust(shop.path(), &data), Trust::Given);
    assert_eq!(read_trust(&beside, &data), Trust::Given);
    assert_eq!(read_trust(other.path(), &data), Trust::NotGiven);

    settings.stop_trusting(&trusted[0]).unwrap();
    assert_eq!(read_trust(&beside, &data), Trust::NotGiven);
}

#[test]
fn work_of_others_is_never_trusted_by_itself() {
    let (own, of_others) = (work_of("Test"), work_of("someone"));
    let data = TempDir::new().unwrap();
    let settings = SettingsFile::in_folder(data.path());
    for folder in [own.path(), of_others.path()] {
        let repository = find_repository(folder).unwrap();
        settings.trust_repository(&repository).unwrap();
    }

    assert_eq!(read_trust(own.path(), &data), Trust::Given);
    assert_eq!(read_trust(of_others.path(), &data), Trust::WorkOfOthers);

    let mut comments = CommentStore::open(data.path()).unwrap();
    let worktree = WorktreeKey::find(own.path()).unwrap();
    let link = "https://example.com/pull/7";
    comments.start_pull_request_review(&worktree, link).unwrap();
    assert_eq!(read_trust(own.path(), &data), Trust::WorkOfOthers);
}

#[test]
fn work_of_others_below_a_branch_counts_until_it_is_in_the_main_branch() {
    let worktree = work_of("me");
    let (folder, data) = (worktree.path(), TempDir::new().unwrap());
    let repository = find_repository(folder).unwrap();
    let settings = SettingsFile::in_folder(data.path());
    settings.trust_repository(&repository).unwrap();
    let read = || read_trust_since(folder, "work", &data);
    run_git(folder, &["switch", "--quiet", "--create", "on-top"]);
    assert_eq!(read(), Trust::WorkOfOthers);

    run_git(folder, &["config", "user.name", "Me"]);
    let own = ["commit", "--quiet", "--allow-empty", "--message", "own"];
    run_git(folder, &own);
    assert_eq!(read(), Trust::WorkOfOthers);

    run_git(folder, &["branch", "--force", "main", "work"]);
    assert_eq!(read(), Trust::Given);
}

/// One commit by the test user on a branch, where the user of the repository is `user`.
fn work_of(user: &str) -> TempDir {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    let email = format!("{user}@example.com");
    run_git(folder, &["config", "user.email", &email]);
    run_git(folder, &["switch", "--quiet", "--create", "work"]);
    fs::write(folder.join("notes.txt"), "second").unwrap();
    commit(folder);
    worktree
}

fn read_trust(folder: &Path, data: &TempDir) -> Trust {
    read_trust_since(folder, "main", data)
}

fn read_trust_since(folder: &Path, base: &str, data: &TempDir) -> Trust {
    let code = Compared {
        root: folder,
        version: &Version::Worktree,
        base,
    };
    find_trust(code, data.path()).unwrap()
}
