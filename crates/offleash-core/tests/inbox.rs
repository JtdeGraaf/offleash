mod repository;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use offleash_core::changes::read_changes;
use offleash_core::inbox::{
    Entry, Ticket, Worktree, add_to_inbox, find_worktree, group_by_ticket, read_worktrees,
};
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::version::Version;
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[test]
fn a_repository_is_added_once_whichever_worktree_was_opened() {
    let (repository, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let elsewhere = TempDir::new().unwrap();
    let ticket = elsewhere.path().join("ticket");
    add_worktree(repository.path(), &ticket, "ticket");
    let settings = SettingsFile::in_folder(data.path());
    let main = fs::canonicalize(repository.path()).unwrap();

    for opened in [&ticket, &ticket, &repository.path().to_owned()] {
        add_to_inbox(opened, &settings).unwrap();

        let added = settings.read().unwrap().repositories;
        let added = added.iter().map(|folder| fs::canonicalize(folder).unwrap());
        assert_eq!(added.collect::<Vec<_>>(), std::slice::from_ref(&main));
    }
}

#[test]
fn finds_every_worktree_wherever_it_is() {
    let repository = worktree_with_one_commit();
    let elsewhere = TempDir::new().unwrap();
    add_worktree(
        repository.path(),
        &elsewhere.path().join("ticket"),
        "feat/HUUS-142-share",
    );
    add_worktree(
        repository.path(),
        &elsewhere.path().join("issue"),
        "fix/31-reset",
    );
    add_worktree(repository.path(), &elsewhere.path().join("gone"), "gone");
    fs::remove_dir_all(elsewhere.path().join("gone")).unwrap();

    let mut worktrees = read_worktrees(repository.path(), &default_settings()).unwrap();
    worktrees.sort_by_key(|worktree| worktree.branch.clone());

    let name = repository
        .path()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let found: Vec<_> = worktrees
        .iter()
        .map(|worktree| (worktree.branch.as_deref().unwrap(), worktree.ticket.clone()))
        .collect();
    assert_eq!(
        found,
        [
            (
                "feat/HUUS-142-share",
                Some(Ticket::Key("HUUS-142".to_owned()))
            ),
            (
                "fix/31-reset",
                Some(Ticket::Issue {
                    repository: name.clone(),
                    number: "31".to_owned()
                })
            ),
            ("main", None),
        ]
    );
    assert!(worktrees.iter().all(|worktree| worktree.repository == name));
    assert!(worktrees.iter().all(|worktree| worktree.base == "main"));
    let title = Some("change".to_owned());
    assert!(worktrees.iter().all(|one| one.last_commit == title));
}

#[test]
fn compares_with_the_main_branch_on_the_server_when_there_is_one() {
    let repository = worktree_with_one_commit();
    let base = || {
        let worktrees = read_worktrees(repository.path(), &default_settings()).unwrap();
        worktrees[0].base.clone()
    };
    assert_eq!(base(), "main");

    run_git(
        repository.path(),
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    );

    assert_eq!(base(), "origin/main");
}

#[test]
fn an_edit_counts_as_the_last_change() {
    let repository = worktree_with_one_commit();
    let tomorrow = SystemTime::now() + DAY;
    fs::create_dir(repository.path().join("new")).unwrap();

    // Git doesn't know the folder yet.
    for (path, edited_at) in [("new.txt", tomorrow), ("new/page.txt", tomorrow + DAY)] {
        fs::File::create(repository.path().join(path))
            .unwrap()
            .set_modified(edited_at)
            .unwrap();

        let worktrees = read_worktrees(repository.path(), &default_settings()).unwrap();

        assert_eq!(worktrees[0].last_change, Some(edited_at));
    }
}

#[test]
fn work_on_one_ticket_is_one_entry_with_the_latest_on_top() {
    let share = Some(Ticket::Key("HUUS-142".to_owned()));
    let entries = group_by_ticket(vec![
        worktree("old", None, 9),
        worktree("frontend", share.clone(), 5),
        worktree("other", None, 3),
        worktree("backend", share, 1),
    ]);

    assert_eq!(
        names(&entries),
        [vec!["backend", "frontend"], vec!["other"], vec!["old"]]
    );
}

#[test]
fn a_worktree_is_active_until_its_last_change_is_too_old() {
    let now = SystemTime::now();
    let mut worktree = worktree("work", None, 0);

    worktree.last_change = Some(now - 7 * DAY);
    assert!(worktree.is_active(now, 7));
    worktree.last_change = Some(now - 7 * DAY - Duration::from_secs(1));
    assert!(!worktree.is_active(now, 7));
    worktree.last_change = None;
    assert!(worktree.is_active(now, 7));
}

fn default_settings() -> Settings {
    let folder = TempDir::new().unwrap();
    SettingsFile::in_folder(folder.path()).read().unwrap()
}

fn add_worktree(repository: &Path, path: &Path, branch: &str) {
    let path = path.to_str().unwrap();
    run_git(
        repository,
        &["worktree", "add", "--quiet", "-b", branch, path],
    );
}

fn worktree(name: &str, ticket: Option<Ticket>, days_ago: u32) -> Worktree {
    Worktree {
        path: PathBuf::from(name),
        repository: "shop".to_owned(),
        branch: Some(name.to_owned()),
        ticket,
        base: "main".to_owned(),
        last_change: Some(SystemTime::UNIX_EPOCH + (100 - days_ago) * DAY),
        last_commit: None,
        uncommitted: Vec::new(),
    }
}

fn names(entries: &[Entry]) -> Vec<Vec<&str>> {
    entries
        .iter()
        .map(|entry| {
            entry
                .worktrees
                .iter()
                .map(|one| one.branch.as_deref().unwrap())
                .collect()
        })
        .collect()
}

#[test]
fn a_rebase_that_stopped_halfway_has_a_conflict() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    let settings = SettingsFile::in_folder(folder).read_or_defaults();
    let version = |text| {
        fs::write(folder.join("notes.txt"), text).unwrap();
        commit(folder);
    };
    run_git(folder, &["switch", "--quiet", "--create", "more"]);
    version("mine");
    run_git(folder, &["switch", "--quiet", "main"]);
    version("theirs");
    run_git(folder, &["switch", "--quiet", "more"]);
    assert_eq!(find_worktree(folder, &settings).unwrap().conflicts(), 0);

    let mut rebase = Command::new("git");
    let who = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
    let rebase = rebase.args(who).arg("-C").arg(folder);
    let rebase = rebase.args(["rebase", "main"]);
    assert!(!rebase.output().unwrap().status.success());

    let stopped = find_worktree(folder, &settings).unwrap();
    assert_eq!(stopped.branch.as_deref(), Some("more"));
    assert_eq!(stopped.conflicts(), 1);
    let changes = read_changes(folder, &Version::Worktree, "main", &settings).unwrap();
    assert!(changes[0].has_conflict());
}
