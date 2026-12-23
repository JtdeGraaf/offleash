//! The whole window with real worktrees, used the way a reader does.

use std::fs;
use std::thread::sleep;
use std::time::{Duration, Instant};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, VisualTestContext, init, px, size};
use offleash_core::arrangement::{ArrangedGroup, Arrangements};
use offleash_core::comments::{CommentStore, WorktreeKey};
use offleash_core::pull_requests::{OpenPullRequest, PullRequest, PullRequestStatus, PullRequests};
use offleash_core::reviewed::read_progress;
use offleash_core::screen_thread::{ScreenThread, run_slow_work};
use offleash_core::version::Version;
use offleash_core::window::{WindowRequests, claim_window};
use rusqlite::Connection;
use tempfile::TempDir;

use super::*;
use repository::{commit, run_git, worktree_with_one_commit};

#[path = "../../../offleash-core/tests/repository/mod.rs"]
mod repository;

/// The watch of a worktree runs in real time, so this has to be long enough for a slow computer.
const LONGEST_WAIT: Duration = Duration::from_secs(20);
/// Short waits, so the tests don't have to wait either. No pull requests: those need the internet.
const SETTINGS: &str = r#"{
    "refreshMilliseconds": 20,
    "pullRequestRefreshSeconds": 100000,
    "watch": { "quietMilliseconds": 20, "longestWaitMilliseconds": 50, "checkMilliseconds": 20 }
}"#;

struct Program<'a> {
    data: TempDir,
    shell: Entity<Shell>,
    cx: &'a mut VisualTestContext,
    /// Fails the test when something slow happens in between the drawing.
    _screen: ScreenThread,
}

#[gpui_kit::test]
fn a_review_opens_with_its_changes_and_the_keys_work_at_once(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);

    program.open(&worktree);
    program.press("f7");

    // The first change is in the group, so stepping leaves the start page.
    program.wait_for("the group", |window, _| {
        window.try_find("finish-group").is_some()
    });
}

#[gpui_kit::test]
fn a_reviewed_group_counts_in_the_inbox(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    assert_eq!(program.wait_for_progress(&worktree, "first"), (0, 1));

    program.press("f7");
    program.press("alt-enter");

    program.wait_until("the progress", |program| {
        program.progress(&worktree, "first") == Some((1, 1))
    });
}

#[gpui_kit::test]
fn a_tab_moves_along_with_the_branch(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);

    switch_to_new_branch(&worktree, "second");

    program.wait_until("the other branch", |program| program.tabs() == ["second"]);
}

#[gpui_kit::test]
fn an_edit_in_a_tab_behind_does_not_count_as_seen(cx: &mut TestAppContext) {
    let (behind, shown) = (worktree_on_branch("behind"), worktree_on_branch("shown"));
    let mut program = Program::start(cx);
    program.open(&behind);
    assert_eq!(program.wait_for_progress(&behind, "behind"), (0, 1));
    program.open(&shown);

    fs::write(behind.path().join("more.txt"), "new").unwrap();
    program.wait_until("the edit", |program| program.count_files("behind") == 2);
    assert_eq!(program.progress(&behind, "behind"), Some((0, 1)));

    program.press("ctrl-shift-tab");
    program.wait_until("the progress", |program| {
        program.progress(&behind, "behind") == Some((0, 2))
    });
}

#[gpui_kit::test]
fn a_comment_is_saved_with_its_line(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);

    program.write_comment("Why?");
    program.press("enter");

    program.wait_until("the comment", |program| {
        let comments = program.comments(&worktree);
        comments == [("notes.txt".to_owned(), 1, "Why?".to_owned())]
    });
    program.wait_until("the closed field", |program| !program.is_writing());
}

#[gpui_kit::test]
fn a_comment_that_can_not_be_saved_keeps_its_text(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Why?");

    let other_program = program.keep_database_busy();
    program.press("enter");
    program.wait_until("the reason", |program| {
        program.on_screen(Review::has_problem_with_comments)
    });
    assert!(program.is_writing());

    other_program.execute_batch("ROLLBACK").unwrap();
    program.press("enter");
    program.wait_until("the closed field", |program| !program.is_writing());
    let comments = program.comments(&worktree);
    assert_eq!(comments, [("notes.txt".to_owned(), 1, "Why?".to_owned())]);
}

#[gpui_kit::test]
fn a_mark_that_can_not_be_saved_is_taken_back(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.press("f7");

    let other_program = program.keep_database_busy();
    program.press("alt-enter");
    program.wait_until("the notice", |program| {
        program.on_screen(Review::has_notice)
    });
    other_program.execute_batch("ROLLBACK").unwrap();

    program.wait_until("the progress", |program| {
        program.progress(&worktree, "first") == Some((0, 1))
    });
    // The first try was the last group, so it went back to the start page.
    program.press("f7");
    program.press("alt-enter");
    program.wait_until("the mark", |program| {
        program.progress(&worktree, "first") == Some((1, 1))
    });
}

#[gpui_kit::test]
fn text_that_is_not_saved_keeps_its_tab_and_the_window_open(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Why?");

    program.press("ctrl-w");
    assert_eq!(program.tabs(), ["first"]);

    program.cx.update(|window, cx| window.input(" Really", cx));
    assert!(!program.cx.simulate_close());
    assert!(program.cx.simulate_close());
}

#[gpui_kit::test]
fn a_comment_that_is_being_written_keeps_its_branch(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Why?");

    switch_to_new_branch(&worktree, "second");
    program.wait_until("the notice", |program| {
        program.on_screen(Review::has_notice)
    });
    assert_eq!(program.tabs(), ["first"]);

    program.press("enter");
    program.wait_until("the other branch", |program| program.tabs() == ["second"]);
    assert_eq!(program.comments(&worktree).len(), 1);
}

#[gpui_kit::test]
fn going_back_returns_to_the_page_before(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.press("f7");
    program.wait_for("the group", |window, _| {
        window.try_find("finish-group").is_some()
    });

    program.press("alt-left");
    program.wait_for("the start page", |window, _| {
        window.try_find("start-review").is_some()
    });

    program.press("alt-right");
    program.wait_for("the group", |window, _| {
        window.try_find("finish-group").is_some()
    });
}

#[gpui_kit::test]
fn side_by_side_is_remembered(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);

    program
        .cx
        .update(|window, cx| window.click("side-by-side", cx));

    program.wait_until("the setting", |program| {
        let settings = SettingsFile::in_folder(program.data.path());
        run_slow_work(|| settings.read().unwrap().side_by_side)
    });
}

#[gpui_kit::test]
fn groups_of_an_ai_tool_show_at_once(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    let has_choice =
        |window: &mut Window, _: &mut App| window.try_find("toggle-own-groups").is_some();
    program
        .cx
        .update(|window, cx| assert!(!has_choice(window, cx)));

    let group = ArrangedGroup {
        title: "Notes".to_owned(),
        note: None,
        paths: vec!["notes.txt".to_owned()],
    };
    run_slow_work(|| {
        let mut arrangements = Arrangements::open(program.data.path()).unwrap();
        arrangements.save(&key_of(&worktree), &[group]).unwrap();
    });

    program.wait_for("the choice between groups", has_choice);
}

#[gpui_kit::test]
fn escape_closes_the_search_and_gives_the_keys_back(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);

    program.press("ctrl-f");
    program.wait_for("the search", |window, _| {
        window.try_find("close-search").is_some()
    });
    program.press("escape");
    program.wait_for("the closed search", |window, _| {
        window.try_find("close-search").is_none()
    });

    // The search left the start page, so this comes back to it.
    program.press("alt-left");
    program.wait_for("the start page", |window, _| {
        window.try_find("start-review").is_some()
    });
}

#[gpui_kit::test]
fn a_base_that_does_not_exist_leaves_a_tab_that_can_be_closed(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.ask(WindowRequest {
        worktree: Some(worktree.path().to_owned()),
        base: Some("nowhere".to_owned()),
        ..WindowRequest::default()
    });
    program.wait_until("the tab", |program| program.tabs() == ["first"]);
    program.wait_until("the reason", |program| {
        program.on_screen(|review, _| review.has_failed())
    });

    program.press("ctrl-w");

    assert_eq!(program.tabs(), [""; 0]);
}

#[gpui_kit::test]
fn a_folder_without_git_is_told_about(cx: &mut TestAppContext) {
    let folder = TempDir::new().unwrap();
    let mut program = Program::start(cx);

    program.ask_for(&folder);

    program.wait_until("the notice", |program| {
        program
            .cx
            .update(|_, cx| program.shell.read(cx).notice.is_some())
    });
    assert_eq!(program.tabs(), [""; 0]);
}

#[gpui_kit::test]
fn a_pull_request_without_a_worktree_opens_from_the_inbox(cx: &mut TestAppContext) {
    let repository = worktree_on_branch("first");
    let folder = repository.path().to_owned();
    run_git(&folder, &["branch", "second"]);
    let fetched = run_slow_work(|| Version::of_branch(&folder, "second").unwrap());
    let mut program = Program::start(cx);
    program.add_to_inbox(&folder);

    program.host_answers(
        &folder,
        vec![
            pull_request(1, "first", fetched.tip()),
            pull_request(2, "second", fetched.tip()),
            pull_request(3, "third", "1234567890123456789012345678901234567890"),
        ],
    );
    program.wait_for("the pull requests", |window, _| {
        window.try_find("pull request 2").is_some()
    });
    program.cx.update(|window, _| {
        // Its worktree is in the inbox already.
        assert!(window.try_find("pull request 1").is_none());
    });

    program.click("pull request 3");
    program.wait_until("the reason", |program| {
        let inbox = program
            .shell
            .read_with(program.cx, |shell, _| shell.inbox.clone());
        inbox.read_with(program.cx, |inbox, _| inbox.has_notice())
    });
    assert_eq!(program.tabs(), [""; 0]);

    program.click("pull request 2");
    program.wait_until("the tab", |program| program.tabs() == ["second"]);
    program.wait_for("the start page", |window, _| {
        window.try_find("start-review").is_some()
    });
    assert_eq!(program.count_files("second"), 1);
}

impl<'a> Program<'a> {
    fn start(cx: &'a mut TestAppContext) -> Self {
        // Git and the watch run on their own threads.
        cx.executor().allow_parking();
        cx.update(|cx| {
            init(cx);
            crate::review::bind_keys(cx);
            bind_keys(cx);
        });
        let data = TempDir::new().unwrap();
        fs::write(data.path().join("settings.json"), SETTINGS).unwrap();
        let lock = claim_window(data.path()).unwrap().unwrap();
        let screen = ScreenThread::begin();
        let mut shell = None;
        let window = cx.open_window(size(px(1300.), px(850.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(lock, data.path().into(), window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        Self {
            data,
            _screen: screen,
            shell: shell.unwrap(),
            cx: VisualTestContext::from_window(window.into(), cx).into_mut(),
        }
    }

    fn add_to_inbox(&mut self, folder: &Path) {
        let settings = SettingsFile::in_folder(self.data.path());
        run_slow_work(|| settings.add_repository(folder).unwrap());
        self.cx.update(|_, cx| {
            let inbox = self.shell.read(cx).inbox.clone();
            inbox.update(cx, |inbox, cx| inbox.keep_reading(cx));
        });
    }

    /// In place of the internet. The real answer comes first, and is empty without a remote.
    fn host_answers(&mut self, folder: &Path, open: Vec<PullRequest>) {
        let inbox = self
            .shell
            .read_with(self.cx, |shell, _| shell.inbox.clone());
        self.wait_until("the first answer", |program| {
            inbox.read_with(program.cx, |inbox, _| inbox.has_asked_about(folder))
        });
        let stacks = open.into_iter().map(|pull_request| {
            vec![OpenPullRequest {
                pull_request,
                is_fetched: true,
            }]
        });
        let found = PullRequests {
            open: stacks.collect(),
            ..PullRequests::default()
        };
        inbox.update(self.cx, |inbox, cx| {
            inbox.take_over_pull_requests(folder.to_owned(), Ok(found), cx);
        });
    }

    fn click(&mut self, id: &'static str) {
        self.cx.update(|window, cx| window.click(id, cx));
        self.cx.run_until_parked();
    }

    fn ask_for(&self, worktree: &TempDir) {
        self.ask(WindowRequest {
            worktree: Some(worktree.path().to_owned()),
            ..WindowRequest::default()
        });
    }

    fn ask(&self, request: WindowRequest) {
        run_slow_work(|| {
            let requests = WindowRequests::open(self.data.path()).unwrap();
            requests.ask(&request).unwrap();
        });
    }

    /// Like a click in the inbox: in front of what is on screen.
    fn open(&mut self, worktree: &TempDir) {
        self.cx.deactivate_window();
        let count = self.tabs().len();
        self.ask_for(worktree);
        self.wait_until("the tab", |program| program.tabs().len() == count + 1);
        self.wait_for("the start page", |window, _| {
            window.try_find("start-review").is_some()
        });
    }

    /// Another program that writes. It is done after `ROLLBACK`.
    fn keep_database_busy(&self) -> Connection {
        let connection = Connection::open(self.data.path().join("offleash.db")).unwrap();
        connection.execute_batch("BEGIN IMMEDIATE").unwrap();
        connection
    }

    fn write_comment(&mut self, text: &str) {
        self.press("f7");
        self.wait_for("the group", |window, _| {
            window.try_find("finish-group").is_some()
        });
        self.press("alt-c");
        self.cx.update(|window, cx| window.input(text, cx));
        assert!(self.is_writing());
    }

    fn press(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn wait_for(&mut self, what: &str, is_there: impl Fn(&mut Window, &mut App) -> bool) {
        self.wait_until(what, |program| {
            program.cx.update(|window, cx| {
                window.render_frame(cx);
                is_there(window, cx)
            })
        });
    }

    fn wait_until(&mut self, what: &str, mut is_true: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + LONGEST_WAIT;
        loop {
            self.cx.run_until_parked();
            if is_true(self) {
                return;
            }
            assert!(Instant::now() < end, "waited too long for {what}");
            let step = Duration::from_millis(20);
            sleep(step);
            self.cx.executor().advance_clock(step);
        }
    }

    fn on_screen<Answer>(&mut self, read: impl FnOnce(&Review, &App) -> Answer) -> Answer {
        self.cx.update(|_, cx| {
            let tabs = &self.shell.read(cx).tabs;
            let shown = &tabs.reviews()[tabs.shown().unwrap()];
            read(shown.review.read(cx), cx)
        })
    }

    fn is_writing(&mut self) -> bool {
        self.on_screen(|review, cx| review.is_writing(cx))
    }

    /// The changed files the tab knows of.
    fn count_files(&mut self, tab: &str) -> usize {
        self.cx.update(|_, cx| {
            let tabs = &self.shell.read(cx).tabs;
            let index = tabs
                .find(|open| open.review.read(cx).name() == tab)
                .unwrap();
            tabs.reviews()[index].review.read(cx).count_files(cx)
        })
    }

    /// How many files the inbox knows as reviewed, and how many there were when the reader last saw them.
    fn progress(&self, worktree: &TempDir, branch: &str) -> Option<(usize, usize)> {
        let key = (key_of(worktree), branch.to_owned());
        let progress = run_slow_work(|| read_progress(self.data.path()).unwrap());
        let (progress, _) = progress.get(&key)?;
        Some((progress.reviewed, progress.files))
    }

    fn wait_for_progress(&mut self, worktree: &TempDir, branch: &str) -> (usize, usize) {
        self.wait_until("the progress", |program| {
            program.progress(worktree, branch).is_some()
        });
        self.progress(worktree, branch).unwrap()
    }

    /// The file, line and text of each one.
    fn comments(&self, worktree: &TempDir) -> Vec<(String, usize, String)> {
        let comments = run_slow_work(|| {
            let store = CommentStore::open(self.data.path()).unwrap();
            store.read(&key_of(worktree)).unwrap()
        });
        comments
            .into_iter()
            .map(|comment| (comment.place.path, comment.place.line, comment.text))
            .collect()
    }

    fn tabs(&mut self) -> Vec<String> {
        self.cx.update(|_, cx| {
            let tabs = self.shell.read(cx).tabs.reviews().iter();
            tabs.map(|open| open.review.read(cx).name().to_string())
                .collect()
        })
    }
}

fn pull_request(number: u64, branch: &str, commit: &str) -> PullRequest {
    PullRequest {
        number,
        title: format!("Work on {branch}"),
        url: number.to_string(),
        branch: branch.to_owned(),
        commit: commit.to_owned(),
        base: "main".to_owned(),
        is_from_fork: false,
        status: PullRequestStatus::Open,
    }
}

/// With one changed line, compared with `main`.
fn worktree_on_branch(name: &str) -> TempDir {
    let worktree = worktree_with_one_commit();
    switch_to_new_branch(&worktree, name);
    worktree
}

fn switch_to_new_branch(worktree: &TempDir, name: &str) {
    let folder = worktree.path();
    run_git(folder, &["switch", "--quiet", "--create", name, "main"]);
    fs::write(folder.join("notes.txt"), format!("on {name}")).unwrap();
    commit(folder);
}

fn key_of(worktree: &TempDir) -> WorktreeKey {
    WorktreeKey::find(worktree.path()).unwrap()
}
