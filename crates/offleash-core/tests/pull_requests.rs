mod repository;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use offleash_core::comments::{CommentStore, WorktreeKey};
use offleash_core::git::read_git;
use offleash_core::pull_requests::{
    ChecksState, CommentCount, OpenedPullRequests, PullRequest, ReadyToReview, SetUpError, Stage,
    get_newest_commits, has_newest_code, set_up_pull_request,
};
use offleash_core::saved_reviews::SavedReviews;
use offleash_core::settings::SettingsFile;
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

const LINK: &str = "https://github.com/kim/shop/pull/7";

/// A repository as others see it, and the copy of the user.
struct Shop {
    server: TempDir,
    work: TempDir,
    data: TempDir,
}

impl Shop {
    /// The server has pull request 7, from the branch `login`.
    fn new() -> Self {
        let server = worktree_with_one_commit();
        let shop = Self {
            work: TempDir::new().unwrap(),
            data: TempDir::new().unwrap(),
            server,
        };
        run_git(shop.server.path(), &["switch", "--quiet", "-c", "login"]);
        shop.push("login");
        run_git(shop.server.path(), &["switch", "--quiet", "main"]);

        let copy = shop.folder();
        let from = shop.server.path().to_str().unwrap();
        run_git(
            shop.work.path(),
            &["clone", "--quiet", "--single-branch", from, "shop"],
        );
        // The address says which host it is, and git still gets it from this PC.
        let address = "https://github.com/kim/shop.git";
        run_git(&copy, &["remote", "set-url", "origin", address]);
        run_git(
            &copy,
            &["config", &format!("url.{from}.insteadOf"), address],
        );
        shop
    }

    fn folder(&self) -> PathBuf {
        self.work.path().join("shop")
    }

    fn folder_of_pull_request(&self) -> PathBuf {
        self.work.path().join("shop-pr-7")
    }

    /// Another commit on the pull request.
    fn push(&self, text: &str) {
        run_git(self.server.path(), &["switch", "--quiet", "login"]);
        fs::write(self.server.path().join("login.txt"), text).unwrap();
        commit(self.server.path());
        run_git(
            self.server.path(),
            &["update-ref", "refs/pull/7/head", "login"],
        );
        run_git(self.server.path(), &["switch", "--quiet", "main"]);
    }

    fn open(&self, pull_request: &PullRequest) -> Result<ReadyToReview, SetUpError> {
        let settings = SettingsFile::in_folder(self.data.path()).read().unwrap();
        set_up_pull_request(&self.folder(), pull_request, self.data.path(), &settings)
    }

    fn is_someone_elses(&self, folder: &Path) -> bool {
        let comments = CommentStore::open(self.data.path()).unwrap();
        let worktree = WorktreeKey::find(folder).unwrap();
        comments.pull_request_of(&worktree).unwrap().as_deref() == Some(LINK)
    }

    /// What git has besides the refs of the server and of Offleash.
    fn own_branches(&self) -> String {
        read_git(&self.folder(), &["for-each-ref", "refs/heads", "refs/tags"]).unwrap()
    }
}

fn login() -> PullRequest {
    PullRequest {
        number: 7,
        title: "Add login".to_owned(),
        link: LINK.to_owned(),
        author: "sam".to_owned(),
        is_mine: false,
        stage: Stage::Open,
        branch: "login".to_owned(),
        is_from_copy: false,
        target: "main".to_owned(),
        head_commit: String::new(),
        fetched_as: Some("refs/pull/7/head".to_owned()),
        checks: ChecksState::Nothing,
        is_approved: false,
        approved_by: Vec::new(),
        changes_wanted_by: Vec::new(),
        comments: CommentCount::Open(0),
        updated_at: SystemTime::UNIX_EPOCH,
        read_at: SystemTime::UNIX_EPOCH,
    }
}

fn read(folder: &Path, file: &str) -> String {
    fs::read_to_string(folder.join(file)).unwrap()
}

#[test]
fn someone_elses_opens_in_a_worktree_of_its_own_and_changes_no_branch() {
    let shop = Shop::new();
    // Neither a script of the repository nor one that the pull request could bring along may run.
    let script = shop.folder().join(".git/hooks/post-checkout");
    fs::write(
        &script,
        "#!/bin/sh\ntouch \"$(git rev-parse --show-toplevel)/ran.txt\"\n",
    )
    .unwrap();
    let before = shop.own_branches();

    let ready = shop.open(&login()).unwrap();

    let folder = shop.folder_of_pull_request();
    assert_eq!(ready.base.as_deref(), Some("origin/main"));
    assert_eq!(ready.worktree.branch, None);
    assert_eq!(read(&folder, "login.txt"), "login");
    assert!(!folder.join("ran.txt").exists());
    assert_eq!(shop.own_branches(), before);
    assert!(!shop.folder().join("login.txt").exists());
    assert!(shop.is_someone_elses(&folder));
    let opened = OpenedPullRequests::open(shop.data.path()).unwrap();
    let worktree = WorktreeKey::find(&folder).unwrap();
    assert_eq!(opened.link_of(&worktree).unwrap().as_deref(), Some(LINK));
    let review = SavedReviews::read(shop.data.path()).of(&ready.worktree);
    assert_eq!(review.unwrap().pull_request.as_deref(), Some(LINK));
}

#[test]
fn opening_it_again_gets_the_newest_commits_but_never_over_an_edit() {
    let shop = Shop::new();
    shop.open(&login()).unwrap();
    let folder = shop.folder_of_pull_request();

    shop.push("newer");
    shop.open(&login()).unwrap();
    assert_eq!(read(&folder, "login.txt"), "newer");

    shop.push("newest");
    fs::write(folder.join("mine.txt"), "mine").unwrap();
    let refused = shop.open(&login()).err().unwrap();
    assert!(matches!(refused, SetUpError::NotCommitted(_)), "{refused}");
    assert_eq!(read(&folder, "login.txt"), "newer");
    assert_eq!(read(&folder, "mine.txt"), "mine");
}

#[test]
fn commits_that_someone_made_there_are_never_left_behind() {
    let shop = Shop::new();
    shop.open(&login()).unwrap();
    let folder = shop.folder_of_pull_request();
    fs::write(folder.join("mine.txt"), "mine").unwrap();
    commit(&folder);
    let before = read_git(&folder, &["rev-parse", "HEAD"]).unwrap();

    shop.push("newer");
    let refused = shop.open(&login()).err().unwrap();

    assert!(matches!(refused, SetUpError::OwnCommits(_)), "{refused}");
    assert_eq!(read_git(&folder, &["rev-parse", "HEAD"]).unwrap(), before);

    // With a branch on them, nothing gets lost.
    run_git(&folder, &["branch", "kept"]);
    shop.open(&login()).unwrap();
    assert_eq!(read(&folder, "login.txt"), "newer");
}

#[test]
fn a_file_that_git_ignores_is_never_written_over() {
    let shop = Shop::new();
    shop.open(&login()).unwrap();
    let folder = shop.folder_of_pull_request();
    fs::write(shop.folder().join(".git/info/exclude"), "secret.env\n").unwrap();
    fs::write(folder.join("secret.env"), "mine").unwrap();

    fs::write(shop.server.path().join("secret.env"), "theirs").unwrap();
    shop.push("newer");
    for _ in 0..2 {
        let refused = shop.open(&login()).err().unwrap();
        assert!(matches!(refused, SetUpError::Git(_)), "{refused}");
        assert_eq!(read(&folder, "secret.env"), "mine");
        assert_eq!(read(&folder, "login.txt"), "login");
    }

    fs::remove_file(folder.join("secret.env")).unwrap();
    shop.open(&login()).unwrap();
    assert_eq!(read(&folder, "secret.env"), "theirs");
}

#[test]
fn a_rebase_that_is_not_finished_stays_as_it_is() {
    let shop = Shop::new();
    shop.open(&login()).unwrap();
    let folder = shop.folder_of_pull_request();
    let state = read_git(
        &folder,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "rebase-merge",
        ],
    );
    fs::create_dir(state.unwrap().trim_end()).unwrap();

    shop.push("newer");
    let refused = shop.open(&login()).err().unwrap();

    assert!(matches!(refused, SetUpError::Unfinished(_)), "{refused}");
    assert_eq!(read(&folder, "login.txt"), "login");
}

#[test]
fn one_that_was_only_half_made_is_finished_and_still_someone_elses() {
    let shop = Shop::new();
    let folder = shop.folder_of_pull_request();
    run_git(
        &shop.folder(),
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            "--no-checkout",
            folder.to_str().unwrap(),
        ],
    );

    shop.open(&login()).unwrap();

    assert_eq!(read(&folder, "login.txt"), "login");
    assert!(shop.is_someone_elses(&folder));
}

#[test]
fn a_forced_push_is_followed() {
    let shop = Shop::new();
    shop.push("wrong");
    shop.open(&login()).unwrap();
    run_git(
        shop.server.path(),
        &["branch", "--force", "login", "login~1"],
    );
    shop.push("right");

    shop.open(&login()).unwrap();

    assert_eq!(read(&shop.folder_of_pull_request(), "login.txt"), "right");
}

#[test]
fn my_own_gets_its_newest_commits_while_its_branch_is_somewhere_else() {
    let shop = Shop::new();
    let mine = PullRequest {
        is_mine: true,
        ..login()
    };
    shop.open(&mine).unwrap();
    let folder = shop.folder_of_pull_request();
    run_git(&shop.folder(), &["switch", "--quiet", "-c", "login"]);
    shop.push("newer");

    let settings = SettingsFile::in_folder(shop.data.path()).read().unwrap();
    get_newest_commits(&folder, &mine, &settings).unwrap();

    assert_eq!(read(&folder, "login.txt"), "newer");
}

#[test]
fn one_whose_folder_was_deleted_is_made_again() {
    let shop = Shop::new();
    shop.open(&login()).unwrap();
    fs::remove_dir_all(shop.folder_of_pull_request()).unwrap();

    shop.open(&login()).unwrap();

    assert_eq!(read(&shop.folder_of_pull_request(), "login.txt"), "login");
}

#[test]
fn a_folder_that_someone_works_in_stays_as_it_is() {
    let shop = Shop::new();
    let folder = shop.folder_of_pull_request();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("mine.txt"), "mine").unwrap();
    let refused = shop.open(&login()).err().unwrap();
    assert!(matches!(refused, SetUpError::FolderTaken(_)), "{refused}");
    assert_eq!(read(&folder, "mine.txt"), "mine");

    fs::remove_dir_all(&folder).unwrap();
    let path = folder.to_str().unwrap();
    run_git(
        &shop.folder(),
        &["worktree", "add", "--quiet", "-b", "own", path],
    );
    let refused = shop.open(&login()).err().unwrap();
    assert!(matches!(refused, SetUpError::FolderTaken(_)), "{refused}");
    assert!(!folder.join("login.txt").exists());
}

#[test]
fn my_own_opens_where_its_branch_is_checked_out() {
    let shop = Shop::new();
    let mine = PullRequest {
        is_mine: true,
        ..login()
    };
    let ready = shop.open(&mine).unwrap();
    assert_eq!(ready.worktree.branch, None);
    assert!(!shop.is_someone_elses(&shop.folder_of_pull_request()));

    run_git(&shop.folder(), &["switch", "--quiet", "-c", "login"]);
    let ready = shop.open(&mine).unwrap();
    assert_eq!(ready.worktree.branch.as_deref(), Some("login"));
    assert_eq!(ready.base, None);

    let into_another = PullRequest {
        target: "next".to_owned(),
        ..mine
    };
    run_git(shop.server.path(), &["branch", "next"]);
    let ready = shop.open(&into_another).unwrap();
    assert_eq!(ready.base.as_deref(), Some("origin/next"));
}

#[test]
fn names_that_git_could_misread_are_refused() {
    let shop = Shop::new();
    let odd = PullRequest {
        target: "main:refs/heads/main".to_owned(),
        ..login()
    };
    assert!(matches!(shop.open(&odd), Err(SetUpError::OddName(_))));
    let odd = PullRequest {
        fetched_as: Some("refs/heads/a:refs/heads/main".to_owned()),
        ..login()
    };
    assert!(matches!(shop.open(&odd), Err(SetUpError::OddName(_))));
    let copy = PullRequest {
        fetched_as: None,
        ..login()
    };
    assert!(matches!(shop.open(&copy), Err(SetUpError::InCopy(_))));
}

#[test]
fn its_newest_code_is_here_until_there_is_another_commit() {
    let shop = Shop::new();
    let newest = || {
        let head = read_git(shop.server.path(), &["rev-parse", "login"]).unwrap();
        PullRequest {
            head_commit: head.trim_end().to_owned(),
            ..login()
        }
    };
    assert!(!has_newest_code(&shop.folder(), &newest()));

    shop.open(&newest()).unwrap();
    assert!(has_newest_code(&shop.folder(), &newest()));

    shop.push("more");
    assert!(!has_newest_code(&shop.folder(), &newest()));
}
