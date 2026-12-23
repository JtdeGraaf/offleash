mod repository;

use std::fs;
use std::path::Path;

use offleash_core::branches::{BranchPlace, Branches, find_branch, find_pull_request};
use offleash_core::changes::read_changes;
use offleash_core::inbox::find_worktree;
use offleash_core::index::Index;
use offleash_core::language::Languages;
use offleash_core::pull_requests::{PullRequest, PullRequestStatus};
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::version::Version;
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

#[test]
fn a_branch_knows_what_it_is_stacked_on_and_what_is_stacked_on_it() {
    let repository = stack_of_three();
    let folder = repository.path();
    run_git(folder, &["branch", "copy", "step-2"]);
    run_git(folder, &["branch", "idea", "main"]);
    run_git(folder, &["switch", "--quiet", "step-2"]);

    let branches = Branches::read(
        folder,
        &Version::Worktree,
        Some("step-2"),
        &default_settings(),
    )
    .unwrap();

    assert_eq!(branches.above, ["step-3"]);
    assert_eq!(branches.below, ["step-1", "main"]);
    assert_eq!(branches.others, ["copy", "idea"]);
}

#[test]
fn the_main_branch_has_no_stack() {
    let repository = stack_of_three();
    let folder = repository.path();
    run_git(folder, &["switch", "--quiet", "main"]);

    let branches = Branches::read(
        folder,
        &Version::Worktree,
        Some("main"),
        &default_settings(),
    )
    .unwrap();

    assert_eq!(branches.above, [""; 0]);
    assert_eq!(branches.below, ["main"]);
}

#[test]
fn a_pushed_branch_is_named_once_until_it_differs() {
    let repository = stack_of_three();
    let folder = repository.path();
    let below = || {
        let settings = default_settings();
        let branches = Branches::read(folder, &Version::Worktree, Some("step-3"), &settings);
        branches.unwrap().below
    };
    run_git(
        folder,
        &["update-ref", "refs/remotes/origin/step-2", "step-2"],
    );
    assert_eq!(below(), ["step-2", "step-1", "main"]);

    run_git(
        folder,
        &["update-ref", "refs/remotes/origin/step-2", "step-1"],
    );
    assert_eq!(below(), ["step-2", "step-1", "origin/step-2", "main"]);
}

#[test]
fn a_branch_that_is_not_checked_out_is_read_from_git() {
    let repository = stack_of_three();
    let folder = repository.path();
    fs::write(folder.join("Unsaved.java"), "class Unsaved {}").unwrap();

    let place = find_branch(folder, Some("step-2"), &default_settings()).unwrap();

    let BranchPlace::Git { version, base } = place else {
        panic!("it is not checked out");
    };
    assert_eq!(base, "step-1");
    assert_eq!(
        version.list_files(folder).unwrap(),
        ["Step1.java", "Step2.java", "notes.txt"]
    );
    assert_eq!(
        version.read_file(folder, "Step2.java").unwrap(),
        b"class Step2 {}"
    );
    assert!(version.has_file(folder, "Step1.java"));
    assert!(!version.has_file(folder, "Step3.java"));
    let index = Index::of_repository(folder, &version, Languages::load().unwrap()).unwrap();
    let indexed: Vec<_> = index.files().keys().collect();
    assert_eq!(indexed, ["Step1.java", "Step2.java"]);
    let generated = default_settings().generated_files;
    let changes = read_changes(folder, &version, &base, 3, &generated).unwrap();
    let paths: Vec<_> = changes.iter().map(|change| change.path.as_str()).collect();
    assert_eq!(paths, ["Step2.java"]);
}

#[test]
fn a_branch_with_a_worktree_is_opened_there() {
    let repository = stack_of_three();
    let elsewhere = TempDir::new().unwrap();
    let path = elsewhere.path().join("two");
    run_git(
        repository.path(),
        &[
            "worktree",
            "add",
            "--quiet",
            path.to_str().unwrap(),
            "step-2",
        ],
    );

    let place = find_branch(repository.path(), Some("step-2"), &default_settings()).unwrap();

    let BranchPlace::Worktree(worktree) = place else {
        panic!("it is checked out");
    };
    assert_eq!(
        fs::canonicalize(worktree.path).unwrap(),
        fs::canonicalize(path).unwrap()
    );
    assert_eq!(worktree.base, "step-1");
}

#[test]
fn a_pull_request_is_compared_with_the_pushed_branch_it_goes_into() {
    let repository = stack_of_three();
    let folder = repository.path();
    for (pushed, commit) in [
        ("step-1", "step-1"),
        ("step-2", "step-1"),
        ("step-3", "step-3"),
    ] {
        let pushed = format!("refs/remotes/origin/{pushed}");
        run_git(folder, &["update-ref", &pushed, commit]);
    }
    run_git(folder, &["switch", "--quiet", "main"]);
    let commit = Version::of_branch(folder, "step-3")
        .unwrap()
        .tip()
        .to_owned();
    let base_of = |base: &str| {
        let pull_request = pull_request("step-3", &commit, base);
        let found = find_pull_request(folder, &pull_request, &default_settings()).unwrap();
        found.map(|place| match place {
            BranchPlace::Git { version, base } => {
                assert_eq!(
                    (version.branch(), version.tip()),
                    (Some("step-3"), &*commit)
                );
                base
            }
            BranchPlace::Worktree(_) => panic!("it is not checked out"),
        })
    };

    // The same here as on the server.
    assert_eq!(base_of("step-1").as_deref(), Some("step-1"));
    // Here it has work that is not pushed yet.
    assert_eq!(base_of("step-2").as_deref(), Some("origin/step-2"));
    assert_eq!(base_of("never-fetched"), None);
}

#[test]
fn a_pull_request_with_a_commit_that_is_not_fetched_is_not_found() {
    let repository = stack_of_three();
    let folder = repository.path();
    run_git(folder, &["switch", "--quiet", "main"]);
    let newer = "1234567890123456789012345678901234567890";

    let found = find_pull_request(
        folder,
        &pull_request("step-3", newer, "main"),
        &default_settings(),
    );

    assert!(found.unwrap().is_none());
}

fn pull_request(branch: &str, commit: &str, base: &str) -> PullRequest {
    PullRequest {
        number: 1,
        title: String::new(),
        url: String::new(),
        branch: branch.to_owned(),
        commit: commit.to_owned(),
        base: base.to_owned(),
        is_from_fork: false,
        status: PullRequestStatus::Open,
    }
}

#[test]
fn a_branch_is_not_compared_with_its_own_pushed_version() {
    let repository = worktree_with_one_commit();
    let folder = repository.path();
    add_step(folder, 1);
    run_git(
        folder,
        &["update-ref", "refs/remotes/origin/step-1", "step-1"],
    );
    fs::write(folder.join("More.java"), "class More {}").unwrap();
    commit(folder);

    assert_eq!(base_of(folder), "main");
    run_git(folder, &["switch", "--quiet", "main"]);
    run_git(folder, &["branch", "-f", "step-1", "main"]);
    let place = find_branch(folder, Some("origin/step-1"), &default_settings()).unwrap();
    assert!(matches!(place, BranchPlace::Git { base, .. } if base == "main"));
}

#[test]
fn a_branch_that_was_merged_in_is_not_what_it_is_stacked_on() {
    let repository = worktree_with_one_commit();
    let folder = repository.path();
    add_step(folder, 1);
    run_git(folder, &["switch", "--quiet", "main"]);
    add_step(folder, 2);

    merge(folder, "step-1");

    assert_eq!(base_of(folder), "main");
}

#[test]
fn a_branch_stays_stacked_after_merging_new_work_from_below() {
    let repository = stack_of_three();
    let folder = repository.path();
    run_git(folder, &["switch", "--quiet", "step-2"]);
    fs::write(folder.join("More.java"), "class More {}").unwrap();
    commit(folder);
    run_git(folder, &["switch", "--quiet", "step-3"]);

    merge(folder, "step-2");

    assert_eq!(base_of(folder), "step-2");
}

#[test]
fn a_new_branch_is_stacked_before_its_first_commit() {
    let repository = worktree_with_one_commit();
    let folder = repository.path();
    add_step(folder, 1);
    run_git(folder, &["switch", "--quiet", "--create", "step-2"]);
    assert_eq!(base_of(folder), "step-1");

    run_git(folder, &["switch", "--quiet", "step-1"]);
    assert_eq!(base_of(folder), "main");
}

#[test]
fn a_tag_with_the_name_of_a_branch_changes_nothing() {
    let repository = worktree_with_one_commit();
    let folder = repository.path();
    run_git(folder, &["tag", "step-1"]);
    add_step(folder, 1);
    add_step(folder, 2);

    assert_eq!(base_of(folder), "step-1");
    assert_eq!(
        changed_paths(folder, &Version::Worktree, "step-1"),
        ["Step2.java"]
    );
    let version = Version::of_branch(folder, "step-1").unwrap();
    assert_eq!(changed_paths(folder, &version, "main"), ["Step1.java"]);
}

#[test]
fn everything_is_new_in_a_branch_without_a_shared_past() {
    let repository = worktree_with_one_commit();
    let folder = repository.path();
    run_git(folder, &["switch", "--quiet", "--orphan", "pictures"]);
    fs::write(folder.join("one.svg"), "<svg/>").unwrap();
    commit(folder);

    assert_eq!(
        changed_paths(folder, &Version::Worktree, "main"),
        ["one.svg"]
    );
}

fn base_of(folder: &Path) -> String {
    find_worktree(folder, &default_settings()).unwrap().base
}

fn changed_paths(folder: &Path, version: &Version, base: &str) -> Vec<String> {
    let generated = default_settings().generated_files;
    let changes = read_changes(folder, version, base, 3, &generated).unwrap();
    changes.into_iter().map(|change| change.path).collect()
}

fn merge(folder: &Path, branch: &str) {
    run_git(
        folder,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "merge",
            "--quiet",
            "--no-edit",
            "--no-ff",
            branch,
        ],
    );
}

/// `step-3` on `step-2` on `step-1` on `main`, with the last one checked out.
fn stack_of_three() -> TempDir {
    let repository = worktree_with_one_commit();
    for step in 1..=3 {
        add_step(repository.path(), step);
    }
    repository
}

fn add_step(folder: &Path, step: usize) {
    run_git(
        folder,
        &["switch", "--quiet", "--create", &format!("step-{step}")],
    );
    fs::write(
        folder.join(format!("Step{step}.java")),
        format!("class Step{step} {{}}"),
    )
    .unwrap();
    commit(folder);
}

fn default_settings() -> Settings {
    let folder = TempDir::new().unwrap();
    SettingsFile::in_folder(folder.path()).read().unwrap()
}
