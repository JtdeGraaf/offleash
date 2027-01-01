//! The whole window with real worktrees, used the way a reader does.

use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::thread;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    ElementId, Modifiers, SystemNotificationResponse, TestAppContext, Tiling, VisualTestContext,
    init, point, px, size,
};
use offleash_core::answers::find_place;
use offleash_core::arrangement::{ArrangedGroup, Arrangements};
use offleash_core::comments::{
    About, CommentPlace, CommentStore, NewAnswer, NewComment, Side, WorktreeKey,
};
use offleash_core::discussions::{Discussion, Discussions, Message};
use offleash_core::notes::{
    NewNote, Note, NoteMatch, NotePlace, NoteStore, Proposal, Verdict, WrittenPattern,
};
use offleash_core::open_tabs::{OpenTabs, SavedTab, SavedTabs, SavedTogether};
use offleash_core::page_requests::{
    PageRequest, PageRequests, Versions, WantedPages, WantedPicture,
};
use offleash_core::pull_requests::{
    Check, ChecksState, CommentCount, Group, ListedPullRequest, Mark, PullRequest,
    PullRequestError, PullRequestMarks, ReviewedPullRequest, Stage,
};
use offleash_core::reviewed::read_progress;
use offleash_core::screen_thread::{ScreenThread, run_slow_work};
use offleash_core::settings::{ColorBy, FileListSettings};
use offleash_core::summary::Summaries;
use offleash_core::updates::current_version;
use offleash_core::web_apps::acting::Action;
use offleash_core::web_apps::looking::Looking;
use offleash_core::web_apps::repository_of;
use offleash_core::window::{WindowRequests, claim_window};
use rusqlite::Connection;
use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::pull_requests::PullRequestList;
use crate::side_panel::{ListedReview, PanelEvent, SidePanel};
use repository::{commit, run_git, worktree_with_one_commit};

#[path = "../../../offleash-core/tests/repository/mod.rs"]
mod repository;

/// The watch of a worktree runs in real time, so this has to be long enough for a slow computer.
const LONGEST_WAIT: Duration = Duration::from_secs(20);
/// Short waits, so the tests don't have to wait either. No pull requests: those need the internet.
const SETTINGS: &str = r#"{
    "refreshMilliseconds": 20,
    "pullRequestRefreshSeconds": 100000,
    "updates": { "check": false },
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
fn a_desktop_without_title_bars_gets_one_from_offleash(cx: &mut TestAppContext) {
    let mut program = Program::start(cx);
    let has_title_bar = |program: &mut Program| {
        program.cx.update(|window, cx| {
            window.render_frame(cx);
            window.try_find("title-bar").is_some()
        })
    };
    assert!(!has_title_bar(&mut program));

    let window = program.cx.update(|window, _| window.window_handle());
    let tiling = Tiling::default();
    let decorations = Decorations::Client { tiling };
    program
        .cx
        .simulate_window_decorations_change(window, decorations);

    assert!(has_title_bar(&mut program));
}

/// Only Linux has desktops without title bars, so only there the button does something.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn the_close_button_of_offleash_keeps_text_that_is_not_saved(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Why?");
    let window = program.cx.update(|window, _| window.window_handle());
    let tiling = Tiling::default();
    let decorations = Decorations::Client { tiling };
    program
        .cx
        .simulate_window_decorations_change(window, decorations);

    program.click("close");

    assert!(program.is_writing());
}

#[gpui_kit::test]
fn offleash_puts_itself_in_the_start_menu(cx: &mut TestAppContext) {
    let home = TempDir::new().unwrap();
    let mut program = Program::start_installed(home.path(), cx);

    program.wait_for("the offer", |window, _| {
        window.try_find("add-to-start-menu").is_some()
    });
    program.click("add-to-start-menu");

    program.wait_for("the answer", |window, _| {
        window.try_find("close-setup").is_some()
    });
    let entries = fs::read_dir(home.path().join("menu")).unwrap();
    let names = entries.map(|entry| entry.unwrap().path());
    assert!(
        names
            .into_iter()
            .any(|entry| entry.file_stem().unwrap().eq_ignore_ascii_case("offleash"))
    );
}

#[gpui_kit::test]
fn a_problem_goes_to_a_form_with_the_version_in_it(cx: &mut TestAppContext) {
    let mut program = Program::start(cx);
    program.open_settings("settings about");
    program.wait_for("the link", |window, _| {
        window.try_find("tell-about-problem").is_some()
    });

    program.click("tell-about-problem");

    let link = program.cx.opened_url().unwrap();
    let version = format!("version={}", current_version());
    assert!(link.contains(&version), "{link}");
}

#[gpui_kit::test]
fn an_unpacked_program_installs_itself_and_tells_what_to_ask(cx: &mut TestAppContext) {
    let home = TempDir::new().unwrap();
    let mut installation = installation_in(home.path());
    fs::write(&installation.program, "the program").unwrap();
    installation.folder = home.path().join("own");
    let folder = installation.folder.clone();
    let data = TempDir::new().unwrap();
    let mut program = Program::open_window(data, Some(installation), SETTINGS, cx);

    for button in ["install", "copy-prompt"] {
        program.wait_for(button, |window, _| window.try_find(button).is_some());
        program.click(button);
    }

    let copied = program.cx.read_from_clipboard().unwrap().text().unwrap();
    assert!(copied.contains(&folder.display().to_string()), "{copied}");
    assert!(folder.join("INSTALL.md").exists());
}

#[gpui_kit::test]
fn a_crash_is_told_once(cx: &mut TestAppContext) {
    let (data, folder) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    fs::write(data.path().join("crash-new.txt"), "It broke").unwrap();
    let installation = installation_in(folder.path());
    let mut program = Program::open_window(data, Some(installation), SETTINGS, cx);

    program.wait_for("the crash", |window, _| {
        window.try_find("show-crash").is_some()
    });
    program.click("close-crash");

    program.cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("show-crash").is_none());
    });
    // It can still be read behind the bell.
    program.click("messages");
    program.wait_for("the message", |window, _| {
        window.try_find(("copy-message", 0usize)).is_some()
    });
    let told = fs::read_to_string(program.data.path().join("crash.txt"));
    assert_eq!(told.unwrap(), "It broke");
    assert!(!program.data.path().join("crash-new.txt").exists());
}

fn installation_in(folder: &Path) -> Installation {
    Installation {
        program: folder.join("offleash"),
        folder: folder.to_owned(),
        start_menu: folder.join("menu"),
        skill: folder.join("skill"),
    }
}

#[gpui_kit::test]
fn the_start_menu_is_not_offered_again_after_a_no(cx: &mut TestAppContext) {
    let home = TempDir::new().unwrap();
    let mut program = Program::start_installed(home.path(), cx);
    program.wait_for("the offer", |window, _| {
        window.try_find("add-to-start-menu").is_some()
    });

    program.click("no-start-menu");

    program.wait_until("the choice", |program| {
        let settings = SettingsFile::in_folder(program.data.path());
        !run_slow_work(|| settings.read().unwrap().offer_setup)
    });
    program.cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("add-to-start-menu").is_none());
    });
    assert!(!home.path().join("menu").exists());
}

#[gpui_kit::test]
fn a_newer_version_is_offered_and_can_wait(cx: &mut TestAppContext) {
    let folder = TempDir::new().unwrap();
    let mut program = Program::start_installed_with(folder.path(), &serve_newer_version(), cx);
    let is_offered = |window: &mut Window| window.try_find("install-update").is_some();
    program.wait_for("the offer", |window, _| is_offered(window));

    // There is no such file, so installing it fails and can be tried again.
    program.click("install-update");
    program.wait_for("the end of the update", |window, _| is_offered(window));
    program.click("update-later");

    program.cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(!is_offered(window));
    });

    // The tab bar keeps telling about it.
    program.click("outdated");
    program.wait_for("the offer again", |window, _| is_offered(window));
}

#[gpui_kit::test]
fn looking_for_updates_can_be_turned_off_in_the_settings(cx: &mut TestAppContext) {
    let folder = TempDir::new().unwrap();
    let mut program = Program::start_installed_with(folder.path(), &serve_newer_version(), cx);
    let is_told = |window: &mut Window| {
        window.try_find("outdated").is_some() || window.try_find("install-update").is_some()
    };
    program.wait_for("the offer", |window, _| is_told(window));

    program.click("settings");
    program.wait_for("the switch", |window, _| {
        window.try_find("check-for-updates").is_some()
    });
    program.click("check-for-updates");

    program.wait_for("the end of the offer", |window, _| !is_told(window));
    let file = SettingsFile::in_folder(program.data.path());
    let updates = || run_slow_work(|| file.read().unwrap().updates);
    assert!(!updates().check);

    program.click("check-for-updates");
    program.wait_for("the offer again", |window, _| is_told(window));
    assert!(updates().check);
}

/// Gives back settings that look for updates there.
fn serve_newer_version() -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    let files = ["windows-x64.zip", "linux-x64.tar.gz"].map(|system| {
        serde_json::json!({
            "name": format!("offleash-99.0.0-{system}"),
            "browser_download_url": "http://127.0.0.1:1/missing",
            "digest": "sha256:0",
        })
    });
    let latest = serde_json::json!({ "tag_name": "99.0.0", "html_url": address, "assets": files });
    let latest = latest.to_string();
    thread::spawn(move || {
        for asked in server.incoming() {
            let mut asked = asked.unwrap();
            // Hanging up on a request that was not read counts as an error.
            let mut lines = BufReader::new(asked.try_clone().unwrap()).lines();
            lines.find(|line| line.as_ref().unwrap().is_empty());
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}", latest.len());
            write!(asked, "{head}\r\n\r\n{latest}").unwrap();
        }
    });
    let updates = serde_json::json!({ "check": true, "source": address });
    SETTINGS.replace(r#"{ "check": false }"#, &updates.to_string())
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
fn f7_stops_at_a_picture_and_alt_c_is_about_that_file(cx: &mut TestAppContext) {
    let worktree = worktree_with_one_commit();
    fs::write(worktree.path().join("logo.png"), [0, 1, 2]).unwrap();
    commit(worktree.path());
    switch_to_new_branch(&worktree, "first");
    fs::write(worktree.path().join("logo.png"), [0, 1, 2, 3]).unwrap();
    commit(worktree.path());
    let mut program = Program::start(cx);
    program.open(&worktree);

    program.press("f7");
    assert_eq!(program.shown_paths(), ["notes.txt"]);
    program.press("f7");
    program.wait_until("the picture", |program| {
        program.shown_paths() == ["logo.png"]
    });
    program.press("alt-c");
    program.cx.update(|window, cx| window.input("Too dark", cx));
    program.press("enter");

    let about = |program: &mut Program| {
        run_slow_work(|| {
            let store = CommentStore::open(program.data.path()).unwrap();
            let comments = store.read(&key_of(&worktree)).unwrap();
            comments.first().map(|comment| comment.about.clone())
        })
    };
    program.wait_until("the comment", |program| about(program).is_some());
    assert_eq!(
        about(&mut program),
        Some(About::File("logo.png".to_owned()))
    );
}

#[gpui_kit::test]
fn alt_c_is_about_the_selected_lines(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    fs::write(worktree.path().join("cart.txt"), "one\ntwo\nthree\n").unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.click("start-review");
    program.wait_until("the group", |program| {
        program.shown_paths().contains(&"cart.txt".to_owned())
    });
    let review = program.shown_review();
    program.cx.update(|_, cx| {
        review.update(cx, |review, cx| review.select_lines("cart.txt", 2, 3, cx));
    });

    program.press("alt-c");
    program.cx.update(|window, cx| window.input("Why?", cx));
    program.press("enter");

    program.wait_until("the comment", |program| {
        program.comments(&worktree) == [("cart.txt".to_owned(), 3, "Why?".to_owned())]
    });
}

#[gpui_kit::test]
fn the_keys_still_work_after_going_back_to_the_start_page(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.click("start-review");
    program.click("overview-row");

    program.press("f7");

    program.wait_for("the group", |window, _| {
        window.try_find("finish-group").is_some()
    });
}

#[gpui_kit::test]
fn a_whole_file_and_all_changes_can_be_commented_on(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    let save = |program: &mut Program, text: &'static str| {
        program.cx.update(|window, cx| window.input(text, cx));
        assert!(program.is_writing());
        program.press("enter");
        program.wait_until("the comment", |program| !program.is_writing());
    };

    program.press("alt-c");
    save(&mut program, "Too much at once");
    program.wait_for("the comment on the start page", |window, _| {
        window.try_find(("edit-comment", 1usize)).is_some()
    });

    program.press("f7");
    program.wait_for("the file", |window, _| {
        window.try_find("more for notes.txt").is_some()
    });
    program.choose("more for notes.txt", 1);
    save(&mut program, "Split this file");
    program.wait_for("the comment at the file", |window, _| {
        window.try_find(("edit-comment", 2usize)).is_some()
            && window.try_find(("edit-comment", 1usize)).is_none()
    });

    let saved = run_slow_work(|| {
        let store = CommentStore::open(program.data.path()).unwrap();
        store.read(&key_of(&worktree)).unwrap()
    });
    let saved: Vec<(&About, &str)> = saved
        .iter()
        .map(|comment| (&comment.about, comment.text.as_str()))
        .collect();
    let file = About::File("notes.txt".to_owned());
    assert_eq!(
        saved,
        [
            (&About::Everything, "Too much at once"),
            (&file, "Split this file")
        ]
    );
}

#[gpui_kit::test]
fn one_file_is_reviewed_by_key_and_taken_back(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    fs::write(worktree.path().join("other.txt"), "new\n").unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.press("f7");
    program.wait_for("the group", |window, _| {
        window.try_find("finish-group").is_some()
    });

    program.press("shift-alt-enter");
    program.wait_until("one file", |program| {
        program.progress(&worktree, "first") == Some((1, 2))
    });
    program.press("ctrl-z");
    program.wait_until("no file", |program| {
        program.progress(&worktree, "first") == Some((0, 2))
    });
    program.press("alt-enter");
    program.wait_until("both files", |program| {
        program.progress(&worktree, "first") == Some((2, 2))
    });
}

#[gpui_kit::test]
fn undo_in_a_text_field_never_takes_back_a_mark(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    fs::write(worktree.path().join("other.txt"), "new\n").unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.press("f7");
    program.press("shift-alt-enter");
    program.wait_until("one file", |program| {
        program.progress(&worktree, "first") == Some((1, 2))
    });

    // Once for the text, and once when the field is empty again.
    program.write_comment("Why?");
    program.press("ctrl-z");
    program.press("ctrl-z");
    program.press("ctrl-z");
    program.cx.run_until_parked();

    assert_eq!(program.progress(&worktree, "first"), Some((1, 2)));
    program.cx.update(|window, cx| window.input("Because", cx));
    assert!(program.is_writing());
}

#[gpui_kit::test]
fn a_deleted_file_is_the_one_that_is_reviewed_while_it_fills_the_screen(cx: &mut TestAppContext) {
    let worktree = worktree_with_one_commit();
    fs::write(worktree.path().join("gone.txt"), "gone\n".repeat(400)).unwrap();
    commit(worktree.path());
    switch_to_new_branch(&worktree, "first");
    fs::remove_file(worktree.path().join("gone.txt")).unwrap();
    fs::write(worktree.path().join("another.txt"), "new\n").unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.click("start-review");
    program.press("pagedown");
    program.press("pagedown");
    program.press("shift-alt-enter");

    program.wait_until("the deleted file", |program| {
        program.reviewed_paths() == ["gone.txt"]
    });
}

#[gpui_kit::test]
fn only_what_is_new_since_the_comments_can_be_shown(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let edit = |file: &str, text: &str| fs::write(worktree.path().join(file), text).unwrap();
    edit("same.txt", "same");
    let mut program = Program::start(cx);
    program.open(&worktree);
    let choice = "since-comments";
    program.write_comment("Why?");
    program.press("enter");
    program.wait_until("the closed field", |program| !program.is_writing());
    // Nothing is new yet.
    program.cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(choice).is_none());
    });

    edit("fixed.txt", "fixed");
    program.wait_for("the choice", |window, _| window.try_find(choice).is_some());
    program.click(choice);
    assert_eq!(program.shown_paths(), ["fixed.txt"]);

    program.press("alt-enter");
    program.wait_until("the mark", |program| {
        program.reviewed_paths() == ["fixed.txt"]
    });

    // Another edit is shown at once, the latest first.
    edit("other.txt", "other");
    program.wait_until("the edit", |program| {
        program.shown_paths() == ["other.txt", "fixed.txt"]
    });

    // While the agent is still busy, a second comment doesn't start again.
    program.click(choice);
    program.write_comment("And this?");
    program.press("enter");
    program.wait_until("the closed field", |program| !program.is_writing());
    program.click(choice);
    assert_eq!(program.shown_paths(), ["other.txt", "fixed.txt"]);
}

#[gpui_kit::test]
fn a_file_is_only_marked_after_all_of_it_was_on_screen(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let many: String = (1..60).map(|line| format!("line {line}\n")).collect();
    let file = worktree.path().join("notes.txt");
    fs::write(&file, &many).unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Why?");
    program.press("enter");
    program.wait_until("the closed field", |program| !program.is_writing());
    fs::write(&file, many.replace("line 5\n", "fixed\n")).unwrap();
    let choice = "since-comments";
    program.wait_for("the choice", |window, _| window.try_find(choice).is_some());
    let reviewed = |program: &Program| program.progress(&worktree, "first").map(|(count, _)| count);

    program.click(choice);
    program.click("review notes.txt");
    program.wait_for("the whole file", |window, _| {
        window.try_find("finish-group").is_some()
    });
    assert_eq!(reviewed(&program), Some(0));
    program.click("review notes.txt");
    program.wait_until("the mark", |program| reviewed(program) == Some(1));
}

#[gpui_kit::test]
fn a_reply_keeps_what_the_agent_did_in_sight(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Why?");
    program.press("enter");
    program.wait_until("the closed field", |program| !program.is_writing());
    fs::write(worktree.path().join("fixed.txt"), "fixed").unwrap();
    let choice = "since-comments";
    program.wait_for("the choice", |window, _| window.try_find(choice).is_some());
    run_slow_work(|| {
        let mut store = CommentStore::open(program.data.path()).unwrap();
        let answer = NewAnswer::new("Which one?", true);
        store.resolve(&key_of(&worktree), 1, &answer).unwrap();
    });
    let reply = ("reply-to-comment", 1usize);
    program.wait_for("the answer", |window, _| window.try_find(reply).is_some());
    program.cx.update(|window, cx| window.click(reply, cx));
    program
        .cx
        .update(|window, cx| window.input("The first", cx));
    assert!(program.is_writing());
    program.press("enter");
    program.wait_until("the closed field", |program| !program.is_writing());

    program.click(choice);
    assert_eq!(program.shown_paths(), ["fixed.txt"]);
}

#[gpui_kit::test]
fn a_new_comment_keeps_fixes_that_nobody_read_in_sight(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Why?");
    program.press("enter");
    program.wait_until("the closed field", |program| !program.is_writing());
    fs::write(worktree.path().join("fixed.txt"), "fixed").unwrap();
    let choice = "since-comments";
    program.wait_for("the choice", |window, _| window.try_find(choice).is_some());
    let mut store = run_slow_work(|| {
        let mut store = CommentStore::open(program.data.path()).unwrap();
        let answer = NewAnswer::new("Because", false);
        store.resolve(&key_of(&worktree), 1, &answer).unwrap();
        store
    });
    let reply = ("reply-to-comment", 1usize);
    program.wait_for("the answer", |window, _| window.try_find(reply).is_some());

    program.write_comment("And this?");
    program.press("enter");
    program.wait_until("the second comment", |_| {
        run_slow_work(|| store.read(&key_of(&worktree)).unwrap().len()) == 2
    });

    program.click(choice);
    assert_eq!(program.shown_paths(), ["fixed.txt"]);

    // Also after a comment on that page itself, until the user marks the file.
    run_slow_work(|| {
        let answer = NewAnswer::new("Because", false);
        store.resolve(&key_of(&worktree), 2, &answer).unwrap();
    });
    let reply = ("reply-to-comment", 2usize);
    program.click(choice);
    program.press("f7");
    program.wait_for("the answer", |window, _| window.try_find(reply).is_some());
    program.click(choice);
    program.press("f7");
    program.press("alt-c");
    program.cx.update(|window, cx| window.input("One more", cx));
    assert!(program.is_writing());
    program.press("enter");
    program.wait_until("the closed field", |program| !program.is_writing());
    program.click(choice);
    program.click(choice);
    assert_eq!(program.shown_paths(), ["fixed.txt"]);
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
fn comments_on_someone_elses_pull_request_wait_until_the_review_is_finished(
    cx: &mut TestAppContext,
) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.start_pull_request_review(&worktree);
    program.open(&worktree);
    program.wait_for("whose it is", |window, _| {
        window.try_find("pull-request-website").is_some()
    });

    program.write_comment("Why?");
    program.cx.update(|window, _| {
        assert!(window.try_find("hold-comment").is_none());
    });
    program.press("enter");
    program.wait_until("the held comment", |program| {
        program.count_held(&worktree) == Some(1)
    });

    program.wait_for("the finish button", |window, _| {
        window.try_find("send-comments").is_some()
    });
    program.click("send-comments");
    program.wait_until("the sent comment", |program| {
        program.count_held(&worktree) == Some(0)
    });
    // No agent opened this one, so the user gets the words to ask one.
    let copied = program.cx.read_from_clipboard().unwrap().text().unwrap();
    assert!(copied.contains("https://"), "{copied}");
    assert!(copied.contains("get_comments"), "{copied}");
}

#[gpui_kit::test]
fn a_pull_request_only_becomes_own_work_after_a_warning(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.start_pull_request_review(&worktree);
    program.open(&worktree);
    program.wait_for("whose it is", |window, _| {
        window.try_find("more for pull request").is_some()
    });

    program.choose("more for pull request", 1);
    program.choose("more for pull request", 1);
    assert!(program.has("end-pull-request"));
    assert!(program.is_pull_request(&worktree));
    program.press("escape");
    assert!(!program.has("end-pull-request"));
    program.choose("more for pull request", 1);
    program.click("overview-row");
    program.click("pull-request-row");
    assert!(!program.has("end-pull-request"));

    program.choose("more for pull request", 1);
    program.click("keep-pull-request");
    assert!(!program.has("end-pull-request"));
    assert!(program.is_pull_request(&worktree));

    program.choose("more for pull request", 1);
    program.click("end-pull-request");
    program.wait_until("own work", |program| !program.is_pull_request(&worktree));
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
    // An edit says nothing about the mark, so the reader still has to see it.
    fs::write(worktree.path().join("new.txt"), "new").unwrap();
    program.wait_until("the edit", |program| program.count_files("first") == 2);
    assert!(program.on_screen(Review::has_notice));
    program.click("close-notice");
    assert!(!program.on_screen(Review::has_notice));
    fs::remove_file(worktree.path().join("new.txt")).unwrap();
    program.wait_until("the edit", |program| program.count_files("first") == 1);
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

    // There is no code on the start page.
    assert!(!program.shows("more for notes.txt"));
    program.click("start-review");
    program.choose("view", 1);

    program.wait_until("the setting", |program| {
        let settings = SettingsFile::in_folder(program.data.path());
        run_slow_work(|| settings.read().unwrap().side_by_side)
    });
}

#[gpui_kit::test]
fn changes_in_spaces_can_be_hidden_and_come_back(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let file = worktree.path().join("code.txt");
    fs::write(&file, "one\ntwo\n").unwrap();
    commit(worktree.path());
    run_git(
        worktree.path(),
        &["switch", "--quiet", "--create", "second"],
    );
    fs::write(&file, "  one\n  2\n").unwrap();
    let mut program = Program::start(cx);
    program.ask(WindowRequest {
        worktree: Some(worktree.path().to_owned()),
        base: Some("first".to_owned()),
        ..WindowRequest::default()
    });
    program.wait_for("the start page", |window, _| {
        window.try_find("start-review").is_some()
    });
    program.click("start-review");
    let count = |program: &mut Program| program.on_screen(Review::count_added_lines);
    let all = count(&mut program);

    program.choose("view", 2);
    assert_eq!(count(&mut program), all - 1);
    program.wait_until("the setting", |program| {
        let settings = SettingsFile::in_folder(program.data.path());
        run_slow_work(|| settings.read().unwrap().hide_spaces)
    });

    program.choose("view", 2);
    assert_eq!(count(&mut program), all);
}

#[gpui_kit::test]
fn open_tabs_are_saved(cx: &mut TestAppContext) {
    let (first, second) = (worktree_on_branch("first"), worktree_on_branch("second"));
    let mut program = Program::start(cx);
    program.open(&first);
    program.open(&second);
    program.wait_until("both tabs", |program| {
        program.saved_tabs() == (vec!["first".to_owned(), "second".to_owned()], Some(1))
    });

    program.press("ctrl-w");

    program.wait_until("the tab that is left", |program| {
        program.saved_tabs() == (vec!["first".to_owned()], Some(0))
    });
}

#[gpui_kit::test]
fn the_tabs_of_the_last_time_open_again(cx: &mut TestAppContext) {
    let (first, second) = (worktree_on_branch("first"), worktree_on_branch("second"));
    let gone = TempDir::new().unwrap();
    let data = data_with_tabs(
        &[(&first, "first"), (&gone, "gone"), (&second, "second")],
        2,
    );

    let mut program = Program::start_with(data, cx);

    program.wait_until("the tabs", |program| program.tabs() == ["first", "second"]);
    program.wait_until("the review", |program| program.shown_tab() == Some(1));
    program.wait_for("the start page", |window, _| {
        window.try_find("start-review").is_some()
    });
}

#[gpui_kit::test]
fn what_the_window_was_opened_for_goes_before_the_last_time(cx: &mut TestAppContext) {
    let (first, second) = (worktree_on_branch("first"), worktree_on_branch("second"));
    let data = data_with_tabs(&[(&first, "first")], 0);
    run_slow_work(|| {
        let requests = WindowRequests::open(data.path()).unwrap();
        let worktree = Some(second.path().to_owned());
        requests
            .ask(&WindowRequest {
                worktree,
                ..WindowRequest::default()
            })
            .unwrap();
    });

    let mut program = Program::start_with(data, cx);

    program.wait_until("the tabs", |program| program.tabs() == ["first", "second"]);
    program.wait_for("the start page", |window, _| {
        window.try_find("start-review").is_some()
    });
    assert_eq!(program.shown_tab(), Some(1));
}

#[gpui_kit::test]
fn groups_of_an_ai_tool_show_at_once(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    assert!(!program.on_screen(Review::has_choice_of_groups));

    let group = ArrangedGroup {
        title: "Notes".to_owned(),
        note: None,
        paths: vec!["notes.txt".to_owned()],
    };
    run_slow_work(|| {
        let mut arrangements = Arrangements::open(program.data.path()).unwrap();
        arrangements
            .save(&key_of(&worktree), Some("first"), &[group])
            .unwrap();
    });

    program.wait_until("the choice between groups", |program| {
        program.on_screen(Review::has_choice_of_groups)
    });
    assert!(!program.on_screen(Review::shows_own_groups));
    // After the comment on everything and the explanation.
    program.choose("more for review", 3);
    assert!(program.on_screen(Review::shows_own_groups));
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
    program.click("overview-row");
    program.press("escape");
    program.wait_for("the closed search", |window, _| {
        window.try_find("close-search").is_none()
    });

    program.press("f7");
    program.wait_for("the group", |window, _| {
        window.try_find("finish-group").is_some()
    });
}

#[gpui_kit::test]
fn a_search_goes_through_all_groups(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    fs::write(worktree.path().join("Page.java"), "class Page {}").unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);

    program.press("ctrl-f");
    program.cx.update(|window, cx| window.input("on first", cx));
    program.press("enter");
    let first = program.shown_paths();
    // The field still has the focus.
    program.press("ctrl-a");
    program
        .cx
        .update(|window, cx| window.input("class Page", cx));
    program.press("enter");

    assert_eq!(first, ["notes.txt"]);
    assert_eq!(program.shown_paths(), ["Page.java"]);
}

#[gpui_kit::test]
fn a_search_finds_code_that_did_not_change_too(cx: &mut TestAppContext) {
    let worktree = worktree_with_one_commit();
    fs::write(worktree.path().join("Shop.java"), "\nclass Shop {}\n").unwrap();
    commit(worktree.path());
    switch_to_new_branch(&worktree, "first");
    let mut program = Program::start(cx);
    program.open(&worktree);

    program.press("ctrl-shift-f");
    program.cx.update(|window, cx| window.input("shop", cx));
    program.press("enter");

    program.wait_for("the place", |window, _| {
        window.try_find("close-peek").is_some()
    });
    // The first one closes the search.
    program.press("escape");
    program.wait_for("the closed search", |window, _| {
        window.try_find("close-search").is_none()
    });
    program.press("escape");
    program.wait_for("the closed list", |window, _| {
        window.try_find("close-peek").is_none()
    });
}

#[gpui_kit::test]
fn the_keys_work_after_a_click_on_a_tab(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);

    let tab = program.cx.update(|window, cx| {
        window.render_frame(cx);
        // The tabs of the side panel have numbers too.
        window.find_all(0)[0].bounds()
    });
    let title = tab.origin + point(px(12.), tab.size.height / 2.);
    program.cx.simulate_click(title, Modifiers::default());
    program.press("f7");

    program.wait_for("the group", |window, _| {
        window.try_find("finish-group").is_some()
    });
}

#[gpui_kit::test]
fn the_keys_work_after_a_draft_scrolled_away(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let write_lines = |is_changed: fn(usize) -> bool| {
        let lines = (1..=400).map(|line| match is_changed(line) {
            true => format!("changed {line}\n"),
            false => format!("line {line}\n"),
        });
        fs::write(worktree.path().join("long.txt"), lines.collect::<String>()).unwrap();
    };
    write_lines(|_| false);
    commit(worktree.path());
    write_lines(|line| line == 1 || line > 100);
    let mut program = Program::start(cx);
    program.ask(WindowRequest {
        worktree: Some(worktree.path().to_owned()),
        base: Some("HEAD".to_owned()),
        ..WindowRequest::default()
    });
    program.wait_for("the start page", |window, _| {
        window.try_find("start-review").is_some()
    });
    program.write_comment("Why?");

    program.press("f7");
    program.wait_for("the code below", |window, _| {
        window.try_find("save-comment").is_none()
    });
    program.press("alt-up");

    program.wait_for("the start page", |window, _| {
        window.try_find("start-review").is_some()
    });
    assert!(program.is_writing());
}

#[gpui_kit::test]
fn enter_always_sends_and_ctrl_enter_always_holds(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);

    for (keys, held, count) in [("ctrl-enter", 1, 1), ("enter", 1, 2), ("ctrl-enter", 2, 3)] {
        program.write_comment("Why?");
        program.press(keys);
        program.wait_until("the comment", |program| {
            program.comments(&worktree).len() == count && !program.is_writing()
        });
        assert_eq!(program.count_held(&worktree), Some(held));
    }
}

#[gpui_kit::test]
fn a_closed_tab_comes_back_with_what_it_was_compared_with(cx: &mut TestAppContext) {
    let (first, second) = (worktree_on_branch("first"), worktree_on_branch("second"));
    let mut program = Program::start(cx);
    program.ask(WindowRequest {
        worktree: Some(first.path().to_owned()),
        base: Some("HEAD".to_owned()),
        ..WindowRequest::default()
    });
    program.wait_until("the tab", |program| program.tabs() == ["first"]);
    program.open(&second);
    program.press("ctrl-w");
    program.press("ctrl-w");
    assert_eq!(program.tabs(), [""; 0]);

    program.press("ctrl-shift-t");
    program.press("ctrl-shift-t");
    // There is nothing left to bring back.
    program.press("ctrl-shift-t");

    assert_eq!(program.tabs(), ["first", "second"]);
    assert_eq!(program.shown_tab(), Some(1));
    program.press("ctrl-shift-tab");
    let base = program.on_screen(|review, _| review.as_saved_tab(None).base);
    assert_eq!(base, "HEAD");
}

#[gpui_kit::test]
fn work_in_two_repositories_is_one_review(cx: &mut TestAppContext) {
    let (api, web) = (
        worktree_on_branch("SHOP-7-api"),
        worktree_on_branch("SHOP-7-web"),
    );
    let mut program = Program::start(cx);
    program.open_together(&api, &web);
    assert_eq!(program.shown_tab(), Some(0));
    assert_eq!(program.titles(), [Some("SHOP-7"), Some("SHOP-7")]);

    // The next group is in the other repository.
    program.press("f7");
    program.wait_for("the group", |window, _| {
        window.try_find("finish-group").is_some()
    });
    program.click("finish-group");
    program.wait_until("the other one", |program| program.shown_tab() == Some(1));
    assert_eq!(program.shown_paths(), ["notes.txt"]);
    assert_eq!(program.reviewed_paths(), ["notes.txt"]);

    program.press("ctrl-w");
    assert_eq!(program.tabs(), [""; 0]);
    program.press("ctrl-shift-t");
    assert_eq!(program.tabs(), ["SHOP-7-api", "SHOP-7-web"]);
    assert_eq!(program.titles(), [Some("SHOP-7"), Some("SHOP-7")]);
}

#[gpui_kit::test]
fn the_keys_go_through_both_repositories(cx: &mut TestAppContext) {
    let (api, web) = (worktree_on_branch("api"), worktree_on_branch("web"));
    let mut program = Program::start(cx);
    program.open_together(&api, &web);

    // The only change of the first one, and then the one of the other.
    program.press("f7");
    program.press("f7");
    program.wait_until("the other one", |program| program.shown_tab() == Some(1));
    program.wait_for("the group", |window, _| {
        window.try_find("finish-group").is_some()
    });
    program.press("shift-f7");
    program.wait_until("the first one", |program| program.shown_tab() == Some(0));

    // Back goes to where the reader came from.
    program.press("alt-left");
    program.wait_until("the other one", |program| program.shown_tab() == Some(1));
    program.press("alt-up");
    program.wait_until("the first one", |program| program.shown_tab() == Some(0));

    // The mark is taken back from the other one.
    program.press("alt-enter");
    program.wait_until("the other one", |program| program.shown_tab() == Some(1));
    program.wait_until("the mark", |program| {
        program.reviewed_paths() == ["notes.txt"]
    });
    program.press("ctrl-z");
    program.wait_until("the first one", |program| program.shown_tab() == Some(0));
    program.wait_until("no mark", |program| program.reviewed_paths().is_empty());
}

#[gpui_kit::test]
fn comments_in_both_repositories_are_sent_at_once(cx: &mut TestAppContext) {
    let (api, web) = (worktree_on_branch("api"), worktree_on_branch("web"));
    let mut program = Program::start(cx);
    program.open_together(&api, &web);
    program.write_comment("Why?");
    program.press("ctrl-enter");
    program.wait_until("the comment", |program| program.comments(&api).len() == 1);
    program.press("alt-down");
    program.wait_until("the other one", |program| program.shown_tab() == Some(1));

    program.wait_for("the button", |window, _| {
        window.try_find("send-comments").is_some()
    });
    assert_eq!(program.count_held(&api), Some(1));
    program.click("send-comments");

    program.wait_until("sending", |program| program.count_held(&api) == Some(0));
}

#[gpui_kit::test]
fn a_repository_that_moves_to_another_tab_leaves_the_list_of_the_others(cx: &mut TestAppContext) {
    let worktrees = ["a", "b", "c", "d"].map(worktree_on_branch);
    let [a, b, c, d] = &worktrees;
    let mut program = Program::start(cx);
    program.ask(WindowRequest {
        worktree: Some(a.path().to_owned()),
        together: vec![b.path().to_owned(), c.path().to_owned()],
        ..WindowRequest::default()
    });
    program.wait_until("three lists", |program| program.lists().len() == 3);

    program.ask_together(c, d);
    program.wait_until("four lists", |program| program.lists().len() == 4);

    assert_eq!(program.tabs(), ["a", "b", "c", "d"]);
    let lists = program.lists();
    let shared: Vec<_> = lists.iter().map(|(_, shared)| shared.clone()).collect();
    assert_eq!(shared[0], shared[1]);
    assert_eq!(shared[2], shared[3]);
    assert_ne!(shared[1], shared[2]);
    assert!(shared.iter().all(Option::is_some));
}

#[gpui_kit::test]
fn a_file_of_the_other_repository_comes_on_screen(cx: &mut TestAppContext) {
    let (api, web) = (worktree_on_branch("api"), worktree_on_branch("web"));
    let mut program = Program::start(cx);
    program.open_together(&api, &web);

    let panels = program.lists();
    assert!(panels[0].1.is_some());
    assert_eq!(panels[0].1, panels[1].1);
    let web_list = panels[1].0.clone();
    program.cx.update(|_, cx| {
        let chosen = PanelEvent::ChangeChosen("notes.txt".into());
        web_list.update(cx, |_, cx| cx.emit(chosen));
    });
    program.wait_until("the other one", |program| program.shown_tab() == Some(1));

    // Apart, each has a list of its own again.
    let shell = program.shell.clone();
    program
        .cx
        .update(|_, cx| shell.update(cx, |shell, cx| shell.take_apart(0, cx)));
    let panels = program.lists();
    assert!(panels.iter().all(|(_, shared)| shared.is_none()));
    assert_eq!(program.titles(), [None, None]);
    assert_eq!(program.shown_tab(), Some(1));
}

#[gpui_kit::test]
fn the_same_ticket_in_two_repositories_opens_together_from_the_inbox(cx: &mut TestAppContext) {
    let (api, web) = (
        worktree_on_branch("SHOP-7-api"),
        worktree_on_branch("SHOP-7-web"),
    );
    let repositories = json!([api.path(), web.path()]);
    let settings = SETTINGS.replacen('{', &format!(r#"{{ "repositories": {repositories},"#), 1);
    let mut program = Program::open_window(TempDir::new().unwrap(), None, &settings, cx);
    let button = "together SHOP-7";
    program.wait_for("the button", |window, _| window.try_find(button).is_some());

    program.click(button);

    program.wait_until("both", |program| program.tabs().len() == 2);
    assert_eq!(program.titles(), [Some("SHOP-7"), Some("SHOP-7")]);
    assert_eq!(program.shown_tab(), Some(0));
}

#[gpui_kit::test]
fn reviews_together_are_still_so_the_next_time(cx: &mut TestAppContext) {
    let (api, web) = (worktree_on_branch("api"), worktree_on_branch("web"));
    let other = worktree_on_branch("other");
    let data = data_with_tabs(&[(&api, "api"), (&web, "web"), (&other, "other")], 1);
    run_slow_work(|| {
        let mut store = OpenTabs::open(data.path()).unwrap();
        let mut saved = store.read().unwrap();
        for tab in &mut saved.tabs[..2] {
            tab.together = Some(SavedTogether {
                number: 4,
                title: "Search".to_owned(),
            });
        }
        store.save(&saved).unwrap();
    });

    let mut program = Program::start_with(data, cx);

    program.wait_until("the tabs", |program| {
        program.tabs() == ["api", "web", "other"]
    });
    assert_eq!(program.titles(), [Some("Search"), Some("Search"), None]);
    program.wait_until("the review", |program| program.shown_tab() == Some(1));
    program.press("ctrl-tab");
    assert_eq!(program.shown_tab(), Some(2));
    program.press("ctrl-shift-tab");
    assert_eq!(program.shown_tab(), Some(1));
}

#[gpui_kit::test]
fn a_reader_is_not_taken_away_by_work_in_two_repositories(cx: &mut TestAppContext) {
    let (read, api, web) = (
        worktree_on_branch("read"),
        worktree_on_branch("api"),
        worktree_on_branch("web"),
    );
    let mut program = Program::start(cx);
    program.open(&read);
    program.write_comment("Why?");

    program.ask_together(&api, &web);

    program.wait_until("the tabs", |program| {
        program.tabs() == ["read", "api", "web"]
    });
    assert_eq!(program.shown_tab(), Some(0));
    assert!(program.is_writing());
}

#[gpui_kit::test]
fn how_the_files_look_is_remembered(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    let wanted = FileListSettings {
        folders: true,
        color_by: ColorBy::Change,
    };

    let list = program.lists()[0].0.clone();
    program.cx.update(|_, cx| {
        list.update(cx, |_, cx| cx.emit(PanelEvent::ListChanged(wanted)));
    });

    program.wait_until("the setting", |program| {
        let settings = SettingsFile::in_folder(program.data.path());
        run_slow_work(|| settings.read().unwrap().file_list) == wanted
    });
}

#[gpui_kit::test]
fn the_end_of_a_review_leads_to_the_comments_that_are_left(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Why?");
    program.press("ctrl-enter");
    program.wait_until("the comment", |program| {
        program.count_held(&worktree) == Some(1) && !program.is_writing()
    });

    program.press("alt-enter");
    // Sending it is the next step.
    program.wait_until("the button", |program| program.shows("send-comments"));
    assert!(!program.has("answers") && !program.has("comments with agent"));
    program.click("send-comments");
    program.wait_until("the sent comment", |program| {
        program.has("comments with agent")
    });
    assert!(!program.shows("send-comments"));
    program.click("comments with agent");

    program.wait_for("the comment in the list", |window, _| {
        window.try_find(("comment place", 1usize)).is_some()
    });
}

#[gpui_kit::test]
fn what_others_said_has_a_page_of_its_own(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.save_discussions(&worktree);
    program.open(&worktree);
    let said = ("conversation link", 0usize);
    program.wait_for("the pull request in the list", |window, _| {
        window.try_find("pull-request-row").is_some()
    });
    // The user's own work starts with the overview.
    assert!(program.has("more for review") && !program.has(said));

    program.click("start-review");
    program.click("said in notes.txt");
    assert!(program.has(said));
    program.click(("conversation place", 0usize));
    program.wait_for("the code", |window, _| {
        window.try_find("said in notes.txt").is_some()
    });
    program.press("alt-left");
    assert!(program.has(said));
    assert_eq!(program.count_held(&worktree), None);
}

#[gpui_kit::test]
fn someone_elses_pull_request_starts_at_its_own_page_once(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.start_pull_request_review(&worktree);
    program.open(&worktree);
    program.wait_for("the page", |window, _| {
        window.try_find("more for pull request").is_some()
    });

    program.click("overview-row");
    program.save_discussions(&worktree);
    program.cx.run_until_parked();

    assert!(program.has("more for review") && !program.has("more for pull request"));
}

#[gpui_kit::test]
fn a_click_on_my_own_pull_request_opens_where_its_branch_is(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let address = "https://github.com/kim/shop.git";
    run_git(worktree.path(), &["remote", "add", "origin", address]);
    let mut program = Program::start(cx);
    let mine = PullRequest {
        is_mine: true,
        branch: "first".to_owned(),
        ..pull_request(1)
    };
    let not_there = PullRequest {
        fetched_as: None,
        ..pull_request(2)
    };
    let listed = |pull_request: &PullRequest, group: Group| ListedPullRequest {
        pull_request: pull_request.clone(),
        group,
    };
    let open = vec![
        listed(&not_there, Group::NeedsMyReview),
        listed(&mine, Group::Mine),
        listed(&pull_request(3), Group::Other),
    ];
    program.show_pull_requests(&worktree, open);
    let row = |number: u64| SharedString::from(format!("review {}", pull_request(number).link));
    assert!(program.has(row(1)) && program.has(row(2)) && !program.has(row(3)));
    program.click("other-pull-requests");
    assert!(program.has(row(3)));

    program.click(row(2));
    let has_notice = |program: &mut Program| {
        let list = program.pull_requests();
        program.cx.update(|_, cx| list.read(cx).notice().is_some())
    };
    program.wait_until("the reason", has_notice);
    assert_eq!(program.shown_tab(), None);

    program.click(row(1));
    program.wait_until("the review", |program| program.shown_tab().is_some());
    program.wait_until("its files", |program| {
        program.on_screen(|review, cx| review.comments(cx).is_some())
    });
}

#[gpui_kit::test]
fn a_pull_request_that_took_a_while_opens_behind_what_the_user_does_now(cx: &mut TestAppContext) {
    let (first, second) = (worktree_on_branch("first"), worktree_on_branch("second"));
    let mut program = Program::start(cx);
    program.open(&first);
    let shown = |program: &mut Program| {
        let shell = program.shell.clone();
        program.cx.update(|_, cx| {
            let tabs = &shell.read(cx).tabs;
            (tabs.reviews().len(), tabs.shown())
        })
    };
    let settings = SettingsFile::in_folder(program.data.path());
    let settings = run_slow_work(|| settings.read().unwrap());
    let worktree = run_slow_work(|| find_worktree(second.path(), &settings).unwrap());
    let finish = |program: &mut Program| {
        let list = program.pull_requests();
        let worktree = worktree.clone();
        program.cx.update(|_, cx| {
            list.update(cx, |_, cx| {
                cx.emit(PullRequestReady {
                    worktree,
                    base: None,
                });
            });
        });
        program.cx.run_until_parked();
    };

    finish(&mut program);
    assert_eq!(shown(&mut program), (2, Some(0)));

    let shell = program.shell.clone();
    program
        .cx
        .update(|_, cx| shell.update(cx, |shell, cx| shell.show_inbox(cx)));
    finish(&mut program);
    assert_eq!(shown(&mut program), (2, Some(1)));
}

#[gpui_kit::test]
fn what_an_agent_calls_ready_counts_until_there_are_newer_commits(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    let listed = |number: u64, head_commit: &str, group: Group| ListedPullRequest {
        pull_request: PullRequest {
            head_commit: head_commit.to_owned(),
            ..pull_request(number)
        },
        group,
    };
    let open = |last: &str| {
        vec![
            listed(1, "aaaaaaa1", Group::NeedsMyReview),
            listed(2, "bbbbbbb1", Group::NeedsMyReview),
            // Without a mark, this one is folded.
            listed(3, last, Group::Other),
        ]
    };
    program.show_pull_requests(&worktree, open("ccccccc1"));
    let row = SharedString::from(format!("review {}", pull_request(3).link));
    assert_eq!(program.count_to_review(), 2);
    assert!(!program.has(row.clone()));

    let mark = |number: u64, is_ready: bool, head_commit: &str| {
        let mark = Mark {
            is_ready,
            reason: "The build fails".to_owned(),
            head_commit: head_commit.to_owned(),
            marked_at: SystemTime::now(),
        };
        (pull_request(number).link, mark)
    };
    run_slow_work(|| {
        let mut marks = PullRequestMarks::open(program.data.path()).unwrap();
        let given = [mark(1, false, "aaaaaaa1"), mark(3, true, "ccccccc1")];
        marks.save(&given).unwrap();
    });
    program.wait_until("the mark", |program| program.has(row.clone()));
    assert_eq!(program.count_to_review(), 1);

    program.show_pull_requests(&worktree, open("ccccccc2"));
    assert!(!program.has(row));
    assert_eq!(program.count_to_review(), 0);
}

#[gpui_kit::test]
fn a_host_without_its_program_is_only_told_about_in_the_list(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.show_pull_requests(&worktree, Vec::new());
    let list = program.pull_requests();
    let problems = |program: &mut Program, error: PullRequestError| {
        program.cx.update(|_, cx| {
            list.update(cx, |list, cx| list.show_problem(error, cx));
            let list = list.read(cx);
            (list.problems(false).len(), list.problems(true).len())
        })
    };

    assert_eq!(
        problems(&mut program, PullRequestError::NoProgram("a program")),
        (0, 1)
    );
    let not_logged_in = PullRequestError::NotLoggedIn {
        program: "a program",
        log_in: "log in",
    };
    assert_eq!(problems(&mut program, not_logged_in), (1, 1));
}

#[gpui_kit::test]
fn its_page_tells_what_is_new_on_the_pull_request(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.save_discussions(&worktree);
    program.open(&worktree);
    assert!(!program.has("catch-up"));

    let review = program.shown_review();
    let read = ReviewedPullRequest {
        pull_request: pull_request(7),
        description: "One\n\n".repeat(20),
        failed_checks: vec![Check {
            name: "Build".to_owned(),
            state: ChecksState::Failed,
            link: Some("https://example.com/build".to_owned()),
        }],
        has_newer_commits: true,
        can_catch_up: true,
        new_messages: 2,
    };
    program.cx.update(|_, cx| {
        let shown = review.read(cx).pull_request().clone();
        shown.update(cx, |shown, cx| shown.show_read(read, cx));
    });

    program.wait_for("the pull request", |window, _| {
        window.try_find("newer-commits").is_some()
    });
    // Both would lead to the same page.
    assert!(!program.has("pull-request") && !program.has("catch-up"));
    let new_messages = |program: &mut Program| {
        let shown = review.clone();
        program
            .cx
            .update(|_, cx| shown.read(cx).pull_request().read(cx).new_messages())
    };
    assert_eq!(new_messages(&mut program), 2);

    program.click("newer-commits");

    assert!(program.has("catch-up") && program.has("whole-description"));
    assert!(program.has("pull-request-website"));
    assert!(program.has(("failed-check", 0usize)));
    // This page has all of it already.
    assert!(!program.has("pull-request") && !program.has("newer-commits"));
    assert_eq!(new_messages(&mut program), 0);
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
fn a_review_that_failed_opens_after_it_is_asked_for_again(cx: &mut TestAppContext) {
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

    program.ask_for(&worktree);

    program.wait_until("the changes", |program| program.count_files("first") == 1);
    assert_eq!(program.tabs(), ["first"]);
}

#[gpui_kit::test]
fn a_tab_that_git_can_not_read_for_a_moment_is_kept(cx: &mut TestAppContext) {
    let (first, second) = (worktree_on_branch("first"), worktree_on_branch("second"));
    let head = second.path().join(".git/HEAD");
    fs::write(&head, "broken").unwrap();
    let data = data_with_tabs(&[(&first, "first"), (&second, "second")], 0);
    let mut program = Program::start_with(data, cx);
    program.wait_until("the review", |program| program.shown_tab() == Some(0));

    // Any change saves the tabs again.
    program.press("ctrl-w");

    program.wait_until("the tab that is left", |program| {
        program.saved_tabs() == (vec!["second".to_owned()], None)
    });
}

#[gpui_kit::test]
fn typing_goes_on_after_a_visit_to_another_tab(cx: &mut TestAppContext) {
    let (first, second) = (worktree_on_branch("first"), worktree_on_branch("second"));
    let mut program = Program::start(cx);
    program.open(&first);
    program.open(&second);
    program.write_comment("Why");

    program.press("ctrl-shift-tab");
    program.wait_for("the other tab", |window, _| {
        window.try_find("start-review").is_some()
    });
    program.press("ctrl-tab");
    program.cx.update(|window, cx| {
        window.render_frame(cx);
        window.input("?", cx);
    });
    program.press("enter");

    program.wait_until("the comment", |program| {
        program
            .comments(&second)
            .iter()
            .any(|(_, _, text)| text == "Why?")
    });
}

#[gpui_kit::test]
fn an_ai_tool_does_not_move_the_page_while_the_user_writes(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    fs::write(worktree.path().join("Page.java"), "class Page {}").unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Why?");
    let shown = program.shown_paths();
    let other = ["notes.txt", "Page.java"]
        .into_iter()
        .find(|path| !shown.iter().any(|shown| shown == path));
    program.cx.update(|window, _| window.activate_window());
    program.cx.run_until_parked();

    program.ask(WindowRequest {
        worktree: Some(worktree.path().to_owned()),
        path: Some(other.unwrap().to_owned()),
        ..WindowRequest::default()
    });

    let shell = program.shell.clone();
    program.wait_until("the notice", |program| {
        program.cx.update(|_, cx| shell.read(cx).notice.is_some())
    });
    assert_eq!(program.shown_paths(), shown);
    assert!(program.is_writing());
}

#[gpui_kit::test]
fn an_answer_is_told_by_the_system_and_a_click_opens_its_review(cx: &mut TestAppContext) {
    let (first, second) = (worktree_on_branch("first"), worktree_on_branch("second"));
    cx.update(|cx| cx.set_app_identity("offleash", "Offleash"));
    let mut program = Program::start(cx);
    program.open(&first);
    program.write_comment("Why?");
    program.press("enter");
    program.wait_until("the comment", |program| program.comments(&first).len() == 1);
    program.open(&second);

    program.cx.deactivate_window();
    program.answer_comment(&first);

    let notifications = |program: &Program| program.cx.shown_system_notifications();
    program.wait_until("the notification", |program| {
        notifications(program).len() == 1
    });
    let shown = notifications(&program).remove(0);
    assert_eq!(shown.body, "Answers · 1");
    assert_eq!(program.shown_tab(), Some(1));
    let clicked = SystemNotificationResponse {
        tag: shown.tag,
        action_id: None,
    };
    program.cx.simulate_system_notification_response(clicked);
    program.wait_until("the review", |program| program.shown_tab() == Some(0));
    assert_eq!(program.tabs(), ["first", "second"]);
}

#[gpui_kit::test]
fn a_review_with_an_answer_is_above_newer_work_in_the_inbox(cx: &mut TestAppContext) {
    let (older, newer) = (worktree_on_branch("older"), worktree_on_branch("newer"));
    let data = TempDir::new().unwrap();
    run_slow_work(|| {
        let mut store = CommentStore::open(data.path()).unwrap();
        let comment = NewComment {
            commit: "abc123",
            branch: Some("older"),
            about: &About::Everything,
            text: "Why?",
            is_held: false,
        };
        store.add(&key_of(&older), &comment).unwrap();
        store
            .resolve(&key_of(&older), 1, &NewAnswer::new("Because", false))
            .unwrap();
    });
    let repositories = json!([newer.path(), older.path()]);
    let settings = SETTINGS.replacen('{', &format!(r#"{{ "repositories": {repositories},"#), 1);

    let mut program = Program::open_window(data, None, &settings, cx);

    let ids = [&older, &newer].map(|worktree| {
        let listed = run_slow_work(|| read_folder_of(worktree));
        SharedString::from(listed.display().to_string())
    });
    program.wait_for("both worktrees", |window, _| {
        ids.iter().all(|id| window.try_find(id.clone()).is_some())
    });
    let tops = program.cx.update(|window, _| {
        ids.clone()
            .map(|id| window.try_find(id).unwrap().bounds().origin.y)
    });
    assert!(tops[0] < tops[1]);
}

/// As git writes it, which the inbox shows.
fn read_folder_of(worktree: &TempDir) -> PathBuf {
    let settings = SettingsFile::in_folder(worktree.path()).read().unwrap();
    find_worktree(worktree.path(), &settings).unwrap().path
}

#[gpui_kit::test]
fn f8_goes_to_the_review_that_waits_for_the_user(cx: &mut TestAppContext) {
    let (first, second) = (worktree_on_branch("first"), worktree_on_branch("second"));
    let mut program = Program::start(cx);
    program.open(&first);
    program.write_comment("Why?");
    program.press("enter");
    program.wait_until("the comment", |program| program.comments(&first).len() == 1);
    program.answer_comment(&first);
    program.open(&second);
    assert_eq!(program.shown_tab(), Some(1));

    program.press("f8");
    program.wait_until("the review", |program| program.shown_tab() == Some(0));

    program.press("f8");
    program.wait_for("the notice", |window, _| {
        window.try_find("close-window-notice").is_some()
    });
    assert_eq!(program.shown_tab(), Some(0));
}

#[gpui_kit::test]
fn f8_goes_to_a_pull_request_when_no_review_waits(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    // Without a place to get it from, the list says why it does not open.
    let listed = |number: u64, group: Group| ListedPullRequest {
        pull_request: PullRequest {
            fetched_as: None,
            updated_at: SystemTime::UNIX_EPOCH + Duration::from_secs(number),
            ..pull_request(number)
        },
        group,
    };
    let open = vec![
        listed(1, Group::NeedsMyReview),
        listed(3, Group::Other),
        listed(2, Group::NeedsMyReview),
    ];
    program.open(&worktree);
    let list = program.pull_requests();
    let tried = |program: &mut Program, name: &'static str| {
        // The inbox asked the host again when it came on screen.
        program.show_pull_requests(&worktree, open.clone());
        program.press("f8");
        program.wait_for(name, |_, cx| {
            let notice = list.read(cx).notice();
            notice.is_some_and(|notice| notice.contains(name))
        });
        assert_eq!(program.shown_tab(), None);
    };

    // The newest is at the top of the list.
    tried(&mut program, "#2");
    // The one that did not open is not in the way of the others.
    tried(&mut program, "#1");
}

#[gpui_kit::test]
fn a_tab_has_the_title_of_someone_elses_pull_request(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.start_pull_request_review(&worktree);
    program.open(&worktree);
    program.wait_for("whose it is", |window, _| {
        window.try_find("more for pull request").is_some()
    });
    let titles = |program: &mut Program| {
        let shell = program.shell.clone();
        program.cx.update(|_, cx| shell.read(cx).tab_titles(cx))
    };
    assert_eq!(titles(&mut program), ["first"]);

    let read = ReviewedPullRequest {
        pull_request: PullRequest {
            title: "Add login".to_owned(),
            ..pull_request(7)
        },
        description: String::new(),
        failed_checks: Vec::new(),
        has_newer_commits: false,
        can_catch_up: false,
        new_messages: 0,
    };
    let review = program.shown_review();
    program.cx.update(|_, cx| {
        let shown = review.read(cx).pull_request().clone();
        shown.update(cx, |shown, cx| shown.show_read(read, cx));
    });

    assert_eq!(titles(&mut program), ["Add login"]);
}

#[gpui_kit::test]
fn f8_goes_to_every_answer_in_a_review_before_it_goes_on(cx: &mut TestAppContext) {
    let (first, second) = (worktree_on_branch("first"), worktree_on_branch("second"));
    let mut program = Program::start(cx);
    program.open(&first);
    run_slow_work(|| {
        let mut store = CommentStore::open(program.data.path()).unwrap();
        for (id, path) in [(1, "notes.txt"), (2, "notes.txt")] {
            let comment = NewComment {
                commit: "abc123",
                branch: Some("first"),
                about: &About::File(path.to_owned()),
                text: "Why?",
                is_held: false,
            };
            store.add(&key_of(&first), &comment).unwrap();
            let answer = NewAnswer::new("Because", false);
            store.resolve(&key_of(&first), id, &answer).unwrap();
        }
    });
    let answered =
        |program: &mut Program| program.on_screen(|review, cx| review.count_comments(cx));
    program.wait_until("the answers", |program| answered(program).answered == 2);
    program.open(&second);

    program.press("f8");
    program.wait_until("the review", |program| program.shown_tab() == Some(0));
    let seen =
        |program: &mut Program| program.on_screen(|review, cx| review.has_seen_answer(1, cx));
    program.wait_until("the first answer", |program| seen(program));
    program.press("f8");
    program.cx.run_until_parked();

    assert_eq!(program.shown_tab(), Some(0));
    assert!(!seen(&mut program));
}

#[gpui_kit::test]
fn nothing_is_told_by_the_system_after_the_user_turned_it_off(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    cx.update(|cx| cx.set_app_identity("offleash", "Offleash"));
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Why?");
    program.press("enter");
    program.wait_until("the comment", |program| {
        program.comments(&worktree).len() == 1
    });
    let settings = SettingsFile::in_folder(program.data.path());
    run_slow_work(|| settings.set_show_notifications(false)).unwrap();

    program.cx.deactivate_window();
    program.answer_comment(&worktree);

    // The tab gets the answer as often as the system would.
    let review = |program: &mut Program| program.on_screen(|review, cx| review.count_comments(cx));
    program.wait_until("the answer", |program| review(program).answered == 1);
    program.cx.executor().advance_clock(Duration::from_secs(1));
    program.cx.run_until_parked();
    assert!(program.cx.shown_system_notifications().is_empty());
}

#[gpui_kit::test]
fn an_answer_leads_to_the_line_the_agent_changed(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let folder = worktree.path().to_owned();
    fs::write(folder.join("other.txt"), "one\ntwo\n").unwrap();
    commit(&folder);
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.press("alt-c");
    program.cx.update(|window, cx| window.input("Add two", cx));
    program.press("enter");
    let is_saved = |program: &mut Program| {
        let store = run_slow_work(|| CommentStore::open(program.data.path()).unwrap());
        run_slow_work(|| store.read(&key_of(&worktree)).unwrap().len() == 1)
    };
    program.wait_until("the comment", is_saved);
    run_slow_work(|| {
        let mut store = CommentStore::open(program.data.path()).unwrap();
        let places = [find_place(&folder, "other.txt", 2).unwrap()];
        let answer = NewAnswer {
            places: &places,
            ..NewAnswer::new("Added", false)
        };
        store.resolve(&key_of(&worktree), 1, &answer).unwrap();
    });
    program.wait_for("the link", |window, _| {
        window.try_find("place 1 0").is_some()
    });

    program.click("place 1 0");

    let paths = program.shown_paths();
    assert!(paths.contains(&"other.txt".to_owned()), "{paths:?}");
}

#[gpui_kit::test]
fn a_picture_and_the_size_of_other_files_are_shown_between_the_code(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    fs::write(worktree.path().join("logo.svg"), "<svg/>").unwrap();
    fs::write(worktree.path().join("sound.ogg"), "\0music").unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);

    program.press("alt-down");
    program.press("alt-down");

    assert_eq!(program.shown_paths(), ["logo.svg", "sound.ogg"]);
    for button in ["show in folder logo.svg", "show in folder sound.ogg"] {
        program.wait_for(button, |window, _| window.try_find(button).is_some());
    }
}

#[gpui_kit::test]
fn a_changed_node_of_a_scene_leads_to_its_line(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let scene = "[gd_scene format=3]\n\n[node name=\"Shop\" type=\"Panel\"]\n";
    fs::write(worktree.path().join("shop.tscn"), scene).unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.press("alt-down");
    let node = "part shop.tscn Shop:3";
    program.wait_for(node, |window, _| window.try_find(node).is_some());

    program.click(node);

    assert_eq!(program.shown_paths(), ["shop.tscn"]);
}

#[gpui_kit::test]
fn trust_is_taken_back_in_the_settings(cx: &mut TestAppContext) {
    let home = TempDir::new().unwrap();
    let mut program = Program::start_installed(home.path(), cx);
    let settings = SettingsFile::in_folder(program.data.path());
    run_slow_work(|| settings.trust_repository(Path::new("shop")).unwrap());
    let trusted = || run_slow_work(|| settings.read().unwrap().rendering.trusted_repositories);
    assert_eq!(trusted(), [Path::new("shop")]);

    program.open_settings("settings trusted");
    let first = ("take-back-trust", 0_usize);
    program.wait_for("the trusted repository", |window, _| {
        window.try_find(first).is_some()
    });
    program.click(first);
    program.wait_for("the empty list", |window, _| {
        window.try_find(first).is_none()
    });

    assert!(trusted().is_empty());
}

#[gpui_kit::test]
fn a_file_is_only_rendered_after_the_user_says_yes(cx: &mut TestAppContext) {
    let worktree = worktree_with_a_model();
    let mut program = Program::start_rendering(cx);
    program.open(&worktree);
    program.press("alt-down");
    program.press("alt-down");
    program.wait_for("the link", |window, _| {
        window.try_find("render car.glb").is_some()
    });
    assert!(!program.shows("render once car.glb"));

    program.click("render car.glb");
    program.click("render always car.glb");

    program.wait_until("the picture", |program| {
        !program.shows("render once car.glb") && program.shows("render car.glb")
    });
    let settings = SettingsFile::in_folder(program.data.path());
    let trusted = run_slow_work(|| settings.read().unwrap().rendering.trusted_repositories);
    assert_eq!(trusted.len(), 1);
}

#[gpui_kit::test]
fn work_of_others_is_only_rendered_in_that_review(cx: &mut TestAppContext) {
    let worktree = worktree_with_a_model();
    let mut program = Program::start_rendering(cx);
    program.start_pull_request_review(&worktree);
    program.open(&worktree);
    program.press("alt-down");
    program.press("alt-down");
    program.wait_for("the link", |window, _| {
        window.try_find("render car.glb").is_some()
    });

    program.click("render car.glb");

    assert!(program.shows("render once car.glb"));
    assert!(!program.shows("render always car.glb"));
}

/// The app can't start, so every test ends the same way.
#[gpui_kit::test]
fn pages_of_an_app_are_only_shown_after_the_user_says_yes(cx: &mut TestAppContext) {
    let worktree = worktree_with_a_model();
    let mut settings: serde_json::Value = serde_json::from_str(SETTINGS).unwrap();
    settings["rendering"]["web"]["apps"] = json!([{
        "repository": worktree.path(), "folder": "", "install": [], "installWhenChanged": [],
        "start": ["not-on-this-pc"], "environment": {}, "address": "http://localhost:5173", "pages": ["/"],
    }]);
    let data = TempDir::new().unwrap();
    let mut program = Program::open_window(data, None, &settings.to_string(), cx);
    program.open(&worktree);
    program.open_pages();

    program.click("make pages");
    program.wait_until("the question", |program| program.shows("render once pages"));
    program.click("render once pages");

    program.wait_until("the answer", |program| program.shows("make pages"));
    assert!(!program.shows("render once pages"));
}

#[gpui_kit::test]
fn an_app_is_set_up_in_the_review_that_needs_it(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    fs::write(worktree.path().join("shop.css"), "a {}\n").unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);
    let settings = SettingsFile::in_folder(program.data.path());
    let apps = || run_slow_work(|| settings.read().unwrap().rendering.web.apps);
    program.wait_until("the way to the pages", |program| program.shows("see pages"));

    // The whole form has to be on screen to click on it.
    program.cx.simulate_resize(size(px(1300.), px(1600.)));
    program.click("see pages");
    program.wait_until("the form", |program| program.shows("save app"));
    program.click("app Start");
    program
        .cx
        .update(|window, cx| window.input("npm run dev -- --port {port}", cx));
    program.click("more app fields");
    program.click("app Folder");
    program.cx.update(|window, cx| window.input("../other", cx));
    program.click("more app fields");
    assert!(!program.shows("app Folder"));
    program.click("save app");
    // The address is missing too.
    program.wait_until("the field with the mistake", |program| {
        program.shows("app Folder")
    });
    assert!(apps().is_empty());
    program.click("app Folder");
    program.cx.simulate_keystrokes("ctrl-a backspace");
    program.click("app Address");
    program
        .cx
        .update(|window, cx| window.input("http://localhost:5173", cx));
    program.click("save app");

    program.wait_until("the app", |_| apps().len() == 1);
    assert_eq!(apps()[0].start.last().unwrap(), "{port}");
    program.wait_until("the pages", |program| program.shows("make pages"));
}

#[gpui_kit::test]
fn the_settings_are_a_tab_that_leads_back_to_the_review(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.press("ctrl-,");
    program.click("settings web apps");
    program.wait_until("the list", |program| program.shows("add app"));
    assert!(!program.shows("view"));

    // The tab stays when the user looks at something else.
    program.click("inbox");
    assert!(!program.shows("add app") && program.shows("close-settings"));
    program.press("ctrl-,");
    assert!(program.shows("add app"));
    program.click("close-settings");
    assert!(!program.shows("close-settings") && !program.shows("add app"));
}

#[gpui_kit::test]
fn escape_first_ends_the_search_and_then_the_settings(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.press("ctrl-,");
    program.wait_until("the switches", |program| program.shows("check-for-updates"));

    // The search has the keys already.
    program.cx.update(|window, cx| window.input("notif", cx));
    assert!(program.shows("show-notifications") && program.shows("settings agents"));
    assert!(!program.shows("check-for-updates") && !program.shows("settings trusted"));
    program.press("escape");
    assert!(program.shows("check-for-updates") && program.shows("settings trusted"));
    program.press("escape");

    assert!(!program.shows("close-settings") && program.shows("view"));
}

#[gpui_kit::test]
fn what_the_user_types_in_the_settings_is_saved_or_told_about(cx: &mut TestAppContext) {
    let home = TempDir::new().unwrap();
    let mut program = Program::start_installed(home.path(), cx);
    let settings = SettingsFile::in_folder(program.data.path());
    let read = || run_slow_work(|| settings.read().unwrap());
    program.click("settings");
    program.wait_until("the settings", |program| program.shows("check-for-updates"));
    let type_in = |program: &mut Program, field: &'static str, text: &str| {
        program.click(field);
        program.press("ctrl-a");
        program.cx.update(|window, cx| window.input(text, cx));
        program.press("enter");
    };

    type_in(&mut program, "active days", "never");
    type_in(&mut program, "editor command", "rider --line {line} {path}");
    program.wait_until("the editor", |_| read().editor.program == "rider");
    assert_eq!(read().editor.arguments, ["--line", "{line}", "{path}"]);
    assert_eq!(read().active_days, 7);

    // Also without enter, when the user goes on with something else.
    program.cx.update(|window, _| window.activate_window());
    program.cx.run_until_parked();
    program.click("active days");
    program.press("ctrl-a");
    program.cx.update(|window, cx| window.input("30", cx));
    program.click("editor command");
    program.wait_until("the days", |_| read().active_days == 30);
}

#[gpui_kit::test]
fn a_setup_of_an_agent_is_only_saved_by_the_user(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    let folder = program.data.path().to_owned();
    let settings = SettingsFile::in_folder(&folder);
    let apps = || run_slow_work(|| settings.read().unwrap().rendering.web.apps);
    let proposals = || {
        run_slow_work(|| {
            PageRequests::open(&folder)
                .unwrap()
                .proposals()
                .unwrap()
                .len()
        })
    };
    let propose = |start: &str| {
        let app = json!({
            "repository": run_slow_work(|| repository_of(worktree.path()).unwrap()), "folder": "", "install": [],
            "installWhenChanged": [], "start": [start, "{port}"], "environment": {},
            "address": "http://localhost:5173", "pages": ["/"],
        });
        run_slow_work(|| {
            let requests = PageRequests::open(&folder).unwrap();
            requests
                .propose(&serde_json::from_value(app).unwrap())
                .unwrap();
            requests
                .ask(&key_of(&worktree), &PageRequest::ShowProposal)
                .unwrap();
        });
    };
    let shows =
        |id| move |window: &mut Window, _: &mut App| window.try_find((id, 0usize)).is_some();

    propose("bad");
    program.wait_for("the proposal", shows("decline proposal"));
    assert!(apps().is_empty());
    program.click(("decline proposal", 0usize));
    program.wait_until("no proposal", |_| proposals() == 0);
    assert!(apps().is_empty());

    propose("npm");
    program.wait_for("another proposal", shows("more for proposal"));
    assert!(apps().is_empty());
    program.choose(("more for proposal", 0usize), 1);
    program.wait_until("the app", |_| apps().len() == 1);
    assert_eq!(apps()[0].start, ["npm", "{port}"]);
    program.wait_until("no proposal any more", |_| proposals() == 0);
}

fn look() -> PageRequest {
    PageRequest::Look(Looking::default())
}

fn open() -> PageRequest {
    PageRequest::Open(WantedPages::default(), Looking::default())
}

#[gpui_kit::test]
fn an_agent_gets_no_page_before_the_user_said_yes(cx: &mut TestAppContext) {
    let worktree = worktree_with_a_model();
    let mut settings: serde_json::Value = serde_json::from_str(SETTINGS).unwrap();
    settings["rendering"]["web"]["apps"] = json!([{
        "repository": worktree.path(), "folder": "", "install": [], "installWhenChanged": [],
        "start": ["git", "daemon", "--listen=127.0.0.1", "--port={port}"], "environment": {},
        "address": "data:text/html,shop", "pages": ["/"],
    }]);
    let data = TempDir::new().unwrap();
    let mut program = Program::open_window(data, None, &settings.to_string(), cx);
    program.open(&worktree);
    let requests = run_slow_work(|| PageRequests::open(program.data.path()).unwrap());
    let mut ask = |request: PageRequest| {
        let id = run_slow_work(|| requests.ask(&key_of(&worktree), &request).unwrap());
        let mut answer = None;
        program.wait_until("the answer", |_| {
            answer = run_slow_work(|| requests.take_answer(id).unwrap());
            answer.is_some()
        });
        answer.unwrap().text
    };

    assert!(ask(look()).contains("not open"));
    for request in [PageRequest::Test(String::new()), open()] {
        let answer = ask(request);
        assert!(answer.contains("has to allow"), "{answer}");
    }
    assert!(ask(look()).contains("has to allow"));
    // The user sees the question, although the agent asked.
    assert!(program.shows("render once pages"));
}

/// An app that runs somewhere already, with the same page everywhere.
fn deploy(page: &'static str) -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    thread::spawn(move || {
        for visitor in server.incoming() {
            let mut visitor = visitor.unwrap();
            thread::spawn(move || {
                let lines = BufReader::new(visitor.try_clone().unwrap()).lines();
                lines.map_while(Result::ok).find(|line| line.is_empty());
                let length = page.len();
                let head = format!("Content-Length: {length}\r\nConnection: close");
                // The browser can be gone already.
                let _ = write!(
                    visitor,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{head}\r\n\r\n{page}"
                );
            });
        }
    });
    address
}

#[gpui_kit::test]
fn an_agent_only_looks_at_a_deployed_version_until_the_user_says_yes(cx: &mut TestAppContext) {
    let worktree = worktree_with_a_model();
    let page = "<button onclick='textContent = \"Bought\"'>Buy</button>";
    let mut settings: serde_json::Value = serde_json::from_str(SETTINGS).unwrap();
    settings["rendering"]["web"]["apps"] = json!([{
        "repository": worktree.path(), "folder": "", "install": [], "installWhenChanged": [],
        "start": ["not-on-this-pc"], "environment": {}, "address": "http://localhost:5173", "pages": ["/"],
        "deployed": { "before": deploy(page), "now": deploy(page) },
    }]);
    let data = TempDir::new().unwrap();
    let mut program = Program::open_window(data, None, &settings.to_string(), cx);
    program.open(&worktree);
    program.open_pages();
    let requests = run_slow_work(|| PageRequests::open(program.data.path()).unwrap());
    let ask = |program: &mut Program, request: PageRequest| {
        let id = run_slow_work(|| requests.ask(&key_of(&worktree), &request).unwrap());
        let mut answer = None;
        program.wait_until("the answer", |_| {
            answer = run_slow_work(|| requests.take_answer(id).unwrap());
            answer.is_some()
        });
        answer.unwrap().text
    };
    let buy = || {
        let on = "Buy".to_owned();
        PageRequest::Act(Versions::Before, Action::Click { on }, Looking::default())
    };

    // Nothing of the repository runs, so nobody has to allow that.
    let opened = ask(&mut program, open());
    assert!(opened.contains("This is a deployed version"), "{opened}");
    assert!(opened.contains(">[button] Buy<"), "{opened}");
    // It is the same in both.
    assert_eq!(opened.matches("Buy").count(), 1, "{opened}");
    assert!(!program.shows("let agent use deployed"));

    let refused = ask(&mut program, buy());
    assert!(refused.starts_with("Between") && refused.contains("has to allow"));
    assert!(!refused.contains("Bought"), "{refused}");
    // Looking goes on while the user has the question.
    let seen = ask(&mut program, look());
    assert!(!seen.contains("has to allow"), "{seen}");
    program.click("keep agent from deployed");
    assert!(!program.shows("let agent use deployed"));
    ask(&mut program, buy());
    program.click("let agent use deployed");
    let done = ask(&mut program, buy());
    assert!(done.contains(">[button] Bought (focused)<"), "{done}");
    assert!(done.contains("did not change"), "{done}");

    let id = run_slow_work(|| {
        let wanted = WantedPicture {
            versions: Versions::Before,
            is_whole: false,
            of: Some("Bought".to_owned()),
        };
        requests.ask(&key_of(&worktree), &PageRequest::TakePicture(wanted))
    });
    let mut answer = None;
    program.wait_until("the picture", |_| {
        answer = run_slow_work(|| requests.take_answer(*id.as_ref().unwrap()).unwrap());
        answer.is_some()
    });
    let answer = answer.unwrap();
    let picture = fs::read(answer.picture.unwrap()).unwrap();
    assert!(picture.starts_with(b"\x89PNG"), "{}", answer.text);

    ask(&mut program, PageRequest::Close);
    let closed = ask(&mut program, look());
    assert!(closed.contains("you closed them"), "{closed}");
    ask(&mut program, open());

    // The exact version is code of the repository again.
    program.wait_until("the way to the exact version", |program| {
        program.shows("run code Old")
    });
    program.click("run code Old");
    program.wait_until("the question", |program| program.shows("render once pages"));
}

#[gpui_kit::test]
fn an_app_is_only_removed_after_a_second_click(cx: &mut TestAppContext) {
    let home = TempDir::new().unwrap();
    let mut program = Program::start_installed(home.path(), cx);
    let settings = SettingsFile::in_folder(program.data.path());
    let own = json!({ "rendering": { "web": { "apps": [{
        "repository": home.path(), "folder": "", "install": [], "installWhenChanged": [],
        "start": ["npm"], "environment": {}, "address": "http://localhost:5173", "pages": ["/"],
    }] } } });
    fs::write(program.data.path().join("settings.json"), own.to_string()).unwrap();
    let count = || run_slow_work(|| settings.read().unwrap().rendering.web.apps.len());

    program.open_settings("settings web apps");
    let more = ("more for app", 0usize);
    program.wait_for("the app", move |window, _| window.try_find(more).is_some());
    program.choose(more, 2);
    assert_eq!(count(), 1);
    program.click(("remove app", 0usize));

    program.wait_until("no app", |_| count() == 0);
}

/// The app can't start, so every test of it ends the same way.
fn settings_with_an_app(repository: &Path) -> String {
    let mut settings: serde_json::Value = serde_json::from_str(SETTINGS).unwrap();
    settings["rendering"]["web"]["apps"] = json!([{
        "repository": repository, "folder": "", "install": [], "installWhenChanged": [],
        "start": ["not-on-this-pc"], "environment": {}, "address": "http://localhost:5173", "pages": ["/"],
    }]);
    settings.to_string()
}

#[gpui_kit::test]
fn a_setup_that_is_not_saved_is_not_lost_in_one_click(cx: &mut TestAppContext) {
    let worktree = worktree_with_a_model();
    let settings = settings_with_an_app(worktree.path());
    let data = TempDir::new().unwrap();
    let mut program = Program::open_window(data, None, &settings, cx);
    program.open(&worktree);
    program.open_pages();
    // The whole form has to be on screen to click on it.
    program.cx.simulate_resize(size(px(1300.), px(1200.)));
    program.click("change setup");
    program.wait_until("the list", |program| program.shows("add app"));
    program.click("add app");
    program.click("app Install");
    program.cx.update(|window, cx| window.input("npm ci", cx));

    program.click("leave web apps");
    assert!(program.shows("make pages"));
    program.click("change setup");
    program.wait_until("the form", |program| program.shows("save app"));
    // Another form doesn't take its place.
    program.choose(("more for app", 0usize), 1);
    program.click("close app form");
    assert!(program.shows("save app"));
    program.click("close app form");

    assert!(!program.shows("save app"));
    assert!(program.shows("add app"));
    // There is nothing to lose now.
    program.choose(("more for app", 0usize), 1);
    assert!(program.shows("save app"));
    program.click("close app form");
    assert!(!program.shows("save app"));
}

#[gpui_kit::test]
fn a_test_of_an_app_asks_the_user_first(cx: &mut TestAppContext) {
    let worktree = worktree_with_a_model();
    let settings = settings_with_an_app(worktree.path());
    let data = TempDir::new().unwrap();
    let mut program = Program::open_window(data, None, &settings, cx);
    program.open(&worktree);
    program.open_pages();
    let name = worktree.path().file_name().unwrap().to_str().unwrap();
    let yes = SharedString::from(format!("render once test {name}"));
    program.click("change setup");
    program.wait_until("the list", |program| program.shows("add app"));

    program.click(("test app", 0usize));
    let question = yes.clone();
    program.wait_for("the question", move |window, _| {
        window.try_find(question.clone()).is_some()
    });
    program.click(yes.clone());

    program.wait_for("the answer", move |window, _| {
        window.try_find(yes.clone()).is_none()
    });
    let started = program.data.path().join("web");
    program.wait_until("a copy of the code", |_| started.is_dir());
}

/// Git is on every PC that runs the tests. It is a server that nobody asks anything, because the address is a page itself.
#[gpui_kit::test]
fn the_user_can_go_to_a_page_and_back_to_the_review(cx: &mut TestAppContext) {
    let worktree = worktree_with_a_model();
    let mut settings: serde_json::Value = serde_json::from_str(SETTINGS).unwrap();
    settings["rendering"]["web"]["apps"] = json!([{
        "repository": worktree.path(), "folder": "", "install": [], "installWhenChanged": [],
        "start": ["git", "daemon", "--listen=127.0.0.1", "--port={port}"], "environment": {},
        "address": "data:text/html,shop", "pages": ["/"],
    }]);
    let data = TempDir::new().unwrap();
    let mut program = Program::open_window(data, None, &settings.to_string(), cx);
    program.open(&worktree);
    program.open_pages();
    program.click("make pages");
    program.wait_until("the question", |program| program.shows("render once pages"));
    program.click("render once pages");
    program.wait_until("the picture", |program| program.shows("use page /"));

    program.click("use page /");

    assert!(program.shows("close pages") && !program.shows("make pages"));
    program.click("close pages");
    assert!(program.shows("make pages") && !program.shows("close pages"));
}

/// The other settings of the test stay. Git is no browser, so it never answers.
#[gpui_kit::test]
fn settings_that_change_during_a_review_count_right_away(cx: &mut TestAppContext) {
    let worktree = worktree_with_a_model();
    let mut settings: serde_json::Value = serde_json::from_str(SETTINGS).unwrap();
    settings["rendering"]["web"]["apps"] = json!([{
        "repository": worktree.path(), "folder": "", "install": [], "installWhenChanged": [],
        "start": ["git", "daemon", "--listen=127.0.0.1", "--port={port}"], "environment": {},
        "address": "data:text/html,shop", "pages": ["/"],
    }]);
    let data = TempDir::new().unwrap();
    let mut program = Program::open_window(data, None, &settings.to_string(), cx);
    program.open(&worktree);
    program.open_pages();
    let file = SettingsFile::in_folder(program.data.path());
    let mut browsers = run_slow_work(|| file.read().unwrap().rendering.web.browsers);
    browsers.insert(0, "git".to_owned());
    settings["rendering"]["web"]["browsers"] = json!(browsers);
    fs::write(
        program.data.path().join("settings.json"),
        settings.to_string(),
    )
    .unwrap();

    program.click("make pages");
    program.wait_until("the question", |program| program.shows("render once pages"));
    assert!(!program.shows("try first browser"));
    program.click("render once pages");

    program.wait_until("the picture", |program| program.shows("use page /"));
    assert!(program.shows("try first browser"));
}

#[gpui_kit::test]
fn the_user_chooses_the_browser_in_the_settings(cx: &mut TestAppContext) {
    let home = TempDir::new().unwrap();
    let mut program = Program::start_installed(home.path(), cx);
    let settings = SettingsFile::in_folder(program.data.path());
    // Any two programs will do.
    let own = json!({ "rendering": { "web": { "browsers": ["git", "cargo"] } } });
    fs::write(program.data.path().join("settings.json"), own.to_string()).unwrap();
    let first = || run_slow_work(|| settings.read().unwrap().rendering.web.first_browser);

    program.open_settings("settings web apps");
    program.wait_until("the browsers", |program| program.shows("browser cargo"));
    program.click("browser cargo");
    program.wait_until("the choice", |_| first() == "cargo");
    program.click("any browser");
    program.wait_until("no choice", |_| first().is_empty());
}

fn worktree_with_a_model() -> TempDir {
    let worktree = worktree_on_branch("first");
    // As if the user made the commits.
    let email = ["config", "user.email", "test@example.com"];
    run_git(worktree.path(), &email);
    fs::write(worktree.path().join("car.glb"), "\0car").unwrap();
    worktree
}

#[gpui_kit::test]
fn the_user_can_ask_for_a_summary_while_there_is_none(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    let save = |program: &Program, text| {
        run_slow_work(|| {
            let mut summaries = Summaries::open(program.data.path()).unwrap();
            let key = key_of(&worktree);
            summaries.save(&key, Some("first"), text).unwrap();
        });
    };
    let can_ask = |program: &mut Program| program.on_screen(Review::can_ask_for_summary);

    save(&program, "Short");
    program.wait_until("the summary", |program| !can_ask(program));
    save(&program, "");
    program.wait_until("no summary", can_ask);
    // After the comment on everything.
    program.choose("more for review", 2);

    program.wait_until("asking once", |program| !can_ask(program));
    let mut store = run_slow_work(|| CommentStore::open(program.data.path()).unwrap());
    let key = key_of(&worktree);
    let comments = run_slow_work(|| store.read(&key).unwrap());
    assert!(comments[0].text.contains("set_summary"));

    // The request is of no use to the user once there is a summary.
    save(&program, "Short");
    run_slow_work(|| {
        let answer = NewAnswer::new("Done", false);
        store.resolve(&key, comments[0].id, &answer).unwrap();
    });
    program.wait_until("the closed request", |_| {
        run_slow_work(|| store.read_all(&key).unwrap()[0].is_closed)
    });
}

#[gpui_kit::test]
fn the_start_page_leads_to_a_changed_method(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let code = "class Cart {\n    int total() {\n        return 1;\n    }\n}\n";
    fs::write(worktree.path().join("Cart.java"), code).unwrap();
    let mut program = Program::start(cx);
    program.open(&worktree);

    program.click("New Cart.java:2");

    assert_eq!(program.shown_paths(), ["Cart.java"]);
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
fn a_worktree_opens_after_the_mistake_is_out_of_the_settings(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let data = TempDir::new().unwrap();
    let mut program = Program::open_window(data, None, "{ no settings", cx);
    let has_notice = |program: &mut Program| {
        let shell = program.shell.clone();
        program.cx.update(|_, cx| shell.read(cx).notice.is_some())
    };
    program.wait_until("the mistake", has_notice);

    fs::write(program.data.path().join("settings.json"), SETTINGS).unwrap();
    program.ask_for(&worktree);

    program.wait_until("the tab", |program| program.tabs() == ["first"]);
    assert!(!has_notice(&mut program));
}

#[gpui_kit::test]
fn a_comment_is_remembered_with_a_pattern_of_the_user(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Say it in another way");
    program.press("enter");
    program.wait_until("the comment", |program| !program.is_writing());

    program.ask_to_remember();
    assert_eq!(program.open_comments(&worktree).len(), 2);
    program.click(("write note", 1usize));
    program.wait_until("the form", |program| program.shows("note pattern"));
    program.cx.update(|window, cx| window.input("on (", cx));
    program.press("enter");
    assert!(program.shows("note pattern"));
    assert_eq!(program.read_notes(), []);

    program.press("backspace");
    program.cx.update(|window, cx| window.input("first", cx));
    program.click("save note");

    program.wait_until("the note", |program| program.read_notes().len() == 1);
    let note = program.read_notes().remove(0);
    assert_eq!(note.text, "Say it in another way");
    assert_eq!(note.pattern, written("on first", "*.txt"));
    let place = run_slow_work(|| NotePlace::find(worktree.path(), None).unwrap());
    assert_eq!(note.repository, Some(place.repository));
    // The agent has nothing to propose any more.
    program.wait_until("no request", |program| {
        program.open_comments(&worktree) == ["Say it in another way"]
    });
}

#[gpui_kit::test]
fn the_user_only_has_to_accept_the_note_of_an_agent(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Not like this");
    program.press("enter");
    program.wait_until("the comment", |program| !program.is_writing());
    program.ask_to_remember();
    assert!(!program.shows("note pattern"));

    program.propose("on");
    program.wait_until("what it finds", |program| program.shows("show pattern"));
    assert_eq!(program.read_notes(), []);

    // The user says what has to be better, and gets another one. That it misses the comment is filled in already.
    program.click("improve note");
    program.wait_until("the field", |program| program.shows("note feedback"));
    program
        .cx
        .update(|window, cx| window.input(" Only at the end.", cx));
    program.press("enter");
    let request = "Propose a note to remember comment 1, with the Offleash tool propose_note. The user wants a better one: It has to find the line I commented on. Only at the end. That comment is on notes.txt:1: first, and says: Not like this";
    program.wait_until("the feedback", |program| {
        let sent = program.open_comments(&worktree);
        sent.iter().any(|text| text == request)
    });
    // The form shows which one it is.
    program.click("show pattern");
    program.click("edit proposal");
    program.wait_until("the form", |program| program.shows("note pattern"));
    program.propose("first$");
    program.wait_for("the better one", |window, _| {
        window.find("note pattern").value() == Some("first$")
    });
    program.press("escape");
    program.wait_until("the proposal", |program| program.shows("accept note"));
    program.click("accept note");
    program.wait_until("the note", |program| !program.read_notes().is_empty());

    let note = program.read_notes().remove(0);
    assert_eq!(note.text, "Say it better");
    assert_eq!(note.pattern, written("first$", "*.txt"));
    let place = run_slow_work(|| NotePlace::find(worktree.path(), None).unwrap());
    assert_eq!((note.repository, note.times), (Some(place.repository), 1));
    program.wait_until("only the comment", |program| {
        program.open_comments(&worktree) == ["Not like this"]
    });
}

#[gpui_kit::test]
fn an_agent_also_writes_a_note_in_the_review_of_a_pull_request(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.start_pull_request_review(&worktree);
    program.open(&worktree);
    program.write_comment("Not like this");
    program.press("enter");
    program.wait_until("the comment", |program| !program.is_writing());

    program.ask_to_remember();
    let sent = program.open_comments(&worktree);
    assert_eq!(
        sent,
        [
            "Propose a note to remember comment 1, with the Offleash tool propose_note. That comment is on notes.txt:1: first, and says: Not like this"
        ]
    );
}

#[gpui_kit::test]
fn an_agent_that_proposes_nothing_says_why(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Not like this");
    program.press("enter");
    program.wait_until("the comment", |program| !program.is_writing());
    program.ask_to_remember();
    program.cx.update(|window, _| {
        assert!(window.try_find(("ask again", 1usize)).is_none());
    });
    // It would ask for the same twice.
    assert!(!program.offers_to_remember());
    let answer = |program: &Program, request: i64| {
        run_slow_work(|| {
            let mut store = CommentStore::open(program.data.path()).unwrap();
            let answer = NewAnswer::new("No pattern finds it", false);
            store.resolve(&key_of(&worktree), request, &answer).unwrap();
        });
    };

    answer(&program, 2);
    program.wait_for("the reason", |window, _| {
        window.try_find(("ask again", 1usize)).is_some()
    });
    program.click(("ask again", 1usize));
    program.wait_until("only the new request", |program| {
        program.open_comments(&worktree).len() == 2
    });
    program.wait_for("the wait for an agent", |window, _| {
        window.try_find(("ask again", 1usize)).is_none()
            && window.try_find(("write note", 1usize)).is_some()
    });

    // The same goes for a better one.
    program.propose("on");
    answer(&program, 3);
    program.wait_until("the proposal", |program| program.shows("improve note"));
    program.click("improve note");
    program.wait_until("the field", |program| program.shows("note feedback"));
    program.cx.update(|window, cx| window.input("Better", cx));
    program.press("enter");
    program.wait_until("the feedback", |program| {
        program.open_comments(&worktree).len() == 2
    });
    answer(&program, 4);
    program.wait_until("the end of the request", |program| {
        run_slow_work(|| {
            let store = CommentStore::open(program.data.path()).unwrap();
            let all = store.read_all(&key_of(&worktree)).unwrap();
            all[3].is_closed && !all[0].is_closed
        })
    });
    assert!(program.shows("accept note"));
}

#[gpui_kit::test]
fn a_double_click_saves_a_note_once(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Not like this");
    program.press("enter");
    program.wait_until("the comment", |program| !program.is_writing());
    program.propose("first");
    program.wait_until("the proposal", |program| program.shows("accept note"));

    program.cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("accept note", cx);
        window.click("accept note", cx);
    });

    program.wait_for("the end of it", |window, _| {
        window.try_find("accept note").is_none()
    });
    assert_eq!(program.read_notes().len(), 1);
    // It is remembered, so there is nothing to ask for any more.
    assert!(!program.offers_to_remember());
}

#[gpui_kit::test]
fn a_proposal_from_before_the_review_opened_shows_what_it_finds(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    run_slow_work(|| {
        let about = About::Lines(CommentPlace {
            path: "notes.txt".to_owned(),
            side: Side::New,
            line: 1,
            lines_above: 0,
            code: "on first".to_owned(),
        });
        let comment = NewComment {
            commit: "abc123",
            branch: Some("first"),
            about: &about,
            text: "Not like this",
            is_held: false,
        };
        let store = CommentStore::open(program.data.path()).unwrap();
        store.add(&key_of(&worktree), &comment).unwrap();
    });
    program.propose("first");

    program.open(&worktree);
    program.press("f7");

    program.wait_until("the lines it finds", |program| {
        program.shows("accept note") && program.shows("show pattern")
    });
}

#[gpui_kit::test]
fn a_proposal_is_declined_or_changed_by_hand(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.open(&worktree);
    program.write_comment("Not like this");
    program.press("enter");
    program.wait_until("the comment", |program| !program.is_writing());

    // Nobody asked for this one. The start page shows it too.
    program.propose("first");
    program.wait_until("the proposal", |program| program.shows("decline note"));
    program.press("alt-up");
    program.wait_for("it on the start page", |window, _| {
        window.try_find(("listed proposal", 1usize)).is_some()
    });
    program.click("decline note");
    program.wait_until("the end of it", |program| !program.shows("decline note"));
    assert_eq!(program.read_notes(), []);
    let is_declined = run_slow_work(|| {
        let notes = NoteStore::open(program.data.path()).unwrap();
        notes.is_declined(1).unwrap()
    });
    assert!(is_declined);

    // The user can ask for it after all.
    program.press("f7");
    program.ask_to_remember();
    program.propose("first");
    program.wait_until("the proposal", |program| program.shows("show pattern"));
    assert!(!program.shows("edit proposal"));
    program.click("show pattern");
    program.click("edit proposal");
    program.wait_until("the form", |program| program.shows("note pattern"));
    program.cx.update(|window, cx| window.input("$", cx));
    program.click("save note");
    program.wait_until("the note", |program| !program.read_notes().is_empty());
    assert_eq!(program.read_notes()[0].pattern, written("first$", "*.txt"));
}

#[gpui_kit::test]
fn a_comment_that_a_note_finds_already_counts_with_it(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.remember(&worktree, "first$");
    program.open(&worktree);
    program.write_comment("Not like this");
    program.press("enter");
    // The note is on the same line, until the user answers.
    program.wait_for("both", |window, _| {
        window.try_find(("send note", 0usize)).is_some()
            && window.try_find(("more for comment", 1usize)).is_some()
    });

    program.click_remember();
    program.wait_until("the question", |program| {
        program.shows("count with same note")
    });
    program.click("count with same note");

    program.wait_until("the count", |program| program.read_notes()[0].times == 1);
    assert_eq!(program.open_comments(&worktree), ["Not like this"]);
}

#[gpui_kit::test]
fn a_note_becomes_a_comment_with_one_click(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.remember(&worktree, "on first");
    program.open(&worktree);
    program.wait_for("the note on the start page", |window, _| {
        window.try_find(("open note", 0usize)).is_some()
    });

    program.click(("open note", 0usize));
    program.wait_for("the note at its line", |window, _| {
        window.try_find(("send note", 0usize)).is_some()
    });
    program.click(("send note", 0usize));

    program.wait_until("the count", |program| program.read_notes()[0].times == 1);
    let sent = ("notes.txt".to_owned(), 1, "Say it better".to_owned());
    assert_eq!(program.comments(&worktree), [sent]);
    program.wait_for("only the comment", |window, _| {
        window.try_find(("send note", 0usize)).is_none()
            && window.try_find(("edit-comment", 1usize)).is_some()
    });
}

#[gpui_kit::test]
fn more_lines_of_one_note_are_together_on_the_start_page(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    fs::write(worktree.path().join("notes.txt"), "on first\non second\n").unwrap();
    let mut program = Program::start(cx);
    program.remember(&worktree, "^on ");
    program.open(&worktree);
    program.wait_for("the note on the start page", |window, _| {
        window.try_find(("lines of note", 1usize)).is_some()
    });
    program.cx.update(|window, _| {
        assert!(window.try_find(("open note", 1usize)).is_none());
    });

    program.click(("lines of note", 1usize));
    program.click(("open note", 1usize));

    // Only the first one is shown whole.
    program.wait_for("the lines", |window, _| {
        window.try_find(("send note", 0usize)).is_some()
            && window.try_find(("show note", 1usize)).is_some()
    });
    program.cx.update(|window, _| {
        assert!(window.try_find(("show note", 0usize)).is_none());
    });
    program.click(("show note", 1usize));
    program.wait_for("the whole note", |window, _| {
        window.try_find(("show note", 1usize)).is_none()
    });
}

#[gpui_kit::test]
fn a_note_that_is_often_wrong_is_doubted(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let lines = "on first\non second\non third\n";
    fs::write(worktree.path().join("notes.txt"), lines).unwrap();
    let mut program = Program::start(cx);
    program.remember(&worktree, "^on ");
    program.open(&worktree);
    program.press("f7");

    for left in (0..3_usize).rev() {
        assert!(!program.shows("keep doubted note"));
        program.wait_for("the note", |window, _| {
            window.try_find(("note is fine", left)).is_some()
        });
        program.click(("note is fine", 0usize));
        program.wait_for("one note less", |window, _| {
            window.try_find(("note is fine", left)).is_none()
        });
    }

    program.wait_until("the question", |program| {
        program.shows("delete doubted note")
    });
    program.click("delete doubted note");
    assert_eq!(program.read_notes().len(), 1);
    program.click("delete doubted note");
    program.wait_until("no note", |program| program.read_notes().is_empty());
}

#[gpui_kit::test]
fn what_an_agent_says_about_a_note_is_folded(cx: &mut TestAppContext) {
    let worktree = worktree_on_branch("first");
    let mut program = Program::start(cx);
    program.remember(&worktree, "on first");
    run_slow_work(|| {
        let place = NotePlace::find(worktree.path(), Some("first".to_owned())).unwrap();
        let found = NoteMatch {
            note: 1,
            path: "notes.txt".to_owned(),
            line: 1,
            code: "on first".to_owned(),
            verdict: Verdict::Nothing,
        };
        let mut notes = NoteStore::open(program.data.path()).unwrap();
        notes
            .say_does_not_fit(&place.repository, &found, "It is a name")
            .unwrap();
    });
    program.open(&worktree);
    program.press("f7");

    program.wait_for("the reason", |window, _| {
        window.try_find(("show note", 0usize)).is_some()
    });
    program.cx.update(|window, _| {
        assert!(window.try_find(("send note", 0usize)).is_none());
    });
    program.click(("show note", 0usize));
    program.wait_for("the note", |window, _| {
        window.try_find(("send note", 0usize)).is_some()
    });
}

#[gpui_kit::test]
fn all_notes_are_changed_and_deleted_in_one_place(cx: &mut TestAppContext) {
    let (home, worktree) = (TempDir::new().unwrap(), worktree_on_branch("first"));
    let mut program = Program::start_installed(home.path(), cx);
    program.remember(&worktree, "on first");
    program.open_notes();

    program.choose(("more for note", 1usize), 1);
    program.cx.update(|window, cx| window.input(" now", cx));
    assert!(!program.shows("note pattern"));
    program.click("show note pattern");
    program.click("note pattern");
    program.press("end");
    program.cx.update(|window, cx| window.input("$", cx));
    program.click("save note");
    program.wait_until("the change", |program| {
        program.read_notes()[0].text == "Say it better now"
    });
    let pattern = &program.read_notes()[0].pattern;
    assert_eq!(*pattern, written("on first$", "*.txt"));
    program.wait_for("the end of the form", |window, _| {
        window.try_find(("more for note", 1usize)).is_some()
    });

    program.choose(("more for note", 1usize), 2);
    assert_eq!(program.read_notes().len(), 1);
    program.click(("delete note", 1usize));
    program.wait_until("no note", |program| program.read_notes().is_empty());
    program.click("close-settings");
    assert!(!program.shows("add note"));
}

#[gpui_kit::test]
fn a_note_is_added_without_a_pattern_and_gets_one_from_an_agent(cx: &mut TestAppContext) {
    let (home, worktree) = (TempDir::new().unwrap(), worktree_on_branch("first"));
    let mut program = Program::start_installed(home.path(), cx);
    program.remember(&worktree, "on first");
    program.open_notes();

    // For the repository that the user looks at.
    program.click("note filter");
    for key in ["down", "down", "down", "enter"] {
        program.press(key);
    }
    program.click("add note");
    program.cx.update(|window, cx| window.input("Be kind", cx));
    program.press("enter");
    program.wait_until("the note", |program| program.read_notes().len() == 2);
    let added = program.read_notes().remove(1);
    let place = run_slow_work(|| NotePlace::find(worktree.path(), None).unwrap());
    assert_eq!(added.text, "Be kind");
    assert_eq!(added.pattern, written("", ""));
    assert_eq!(added.repository, Some(place.repository));

    run_slow_work(|| {
        let mut notes = NoteStore::open(program.data.path()).unwrap();
        notes
            .propose_pattern(2, &written("first", "*.txt"))
            .unwrap();
    });
    program.click("close-settings");
    program.open_notes();
    program.wait_for("the pattern", |window, _| {
        window.try_find(("accept pattern", 2usize)).is_some()
    });
    program.click(("accept pattern", 2usize));
    program.wait_until("the change", |program| {
        program.read_notes()[1].pattern == written("first", "*.txt")
    });
}

#[gpui_kit::test]
fn notes_are_exported_and_imported(cx: &mut TestAppContext) {
    let (home, worktree) = (TempDir::new().unwrap(), worktree_on_branch("first"));
    let mut program = Program::start_installed(home.path(), cx);
    program.remember(&worktree, "on first");
    program.open_notes();
    let file = home.path().join("shared.json");

    program.choose_for_notes(2);
    let to = file.clone();
    program.cx.simulate_new_path_selection(|_| Some(to));
    program.wait_until("the file", |_| {
        fs::read_to_string(&file).is_ok_and(|text| text.contains("on first"))
    });
    program.choose(("more for note", 1usize), 2);
    program.click(("delete note", 1usize));
    program.wait_until("no note", |program| program.read_notes().is_empty());

    // For all repositories, because nothing says any more which one it was.
    program.click("note filter");
    for key in ["down", "down", "enter"] {
        program.press(key);
    }
    program.choose_for_notes(1);
    let from = file.clone();
    program
        .cx
        .simulate_path_prompt_response(|_| Some(vec![from]));
    program.wait_until("the question", |program| program.shows("accept import"));
    assert_eq!(program.read_notes(), []);
    program.click("accept import");
    program.wait_until("the note", |program| program.read_notes().len() == 1);
    let note = program.read_notes().remove(0);
    assert_eq!(note.pattern, written("on first", "*.txt"));
    assert_eq!(
        (note.text.as_str(), note.repository),
        ("Say it better", None)
    );
}

fn written(code: &str, files: &str) -> WrittenPattern {
    WrittenPattern {
        code: code.to_owned(),
        files: files.to_owned(),
    }
}

impl<'a> Program<'a> {
    fn start(cx: &'a mut TestAppContext) -> Self {
        Self::start_with(TempDir::new().unwrap(), cx)
    }

    /// As if Offleash is installed with this start menu.
    fn start_installed(home: &Path, cx: &'a mut TestAppContext) -> Self {
        Self::start_installed_with(home, SETTINGS, cx)
    }

    fn start_installed_with(home: &Path, settings: &str, cx: &'a mut TestAppContext) -> Self {
        let installation = installation_in(home);
        Self::open_window(TempDir::new().unwrap(), Some(installation), settings, cx)
    }

    /// With a program that is not on this PC, so every test ends the same way.
    fn start_rendering(cx: &'a mut TestAppContext) -> Self {
        let mut settings: serde_json::Value = serde_json::from_str(SETTINGS).unwrap();
        let programs = json!(["not-on-this-pc"]);
        settings["rendering"]["renderers"]["Blender"]["programs"] = programs;
        Self::open_window(TempDir::new().unwrap(), None, &settings.to_string(), cx)
    }

    fn read_notes(&self) -> Vec<Note> {
        run_slow_work(|| {
            let notes = NoteStore::open(self.data.path()).unwrap();
            notes.read_all().unwrap()
        })
    }

    /// Without a comment that asked for it.
    fn remember(&self, worktree: &TempDir, pattern: &str) {
        run_slow_work(|| {
            let place = NotePlace::find(worktree.path(), None).unwrap();
            let note = NewNote {
                text: "Say it better".to_owned(),
                pattern: written(pattern, "*.txt"),
                repository: Some(place.repository.clone()),
            };
            let mut notes = NoteStore::open(self.data.path()).unwrap();
            notes.add(&note, 0, &place.repository).unwrap();
        });
    }

    fn open_settings(&mut self, part: &'static str) {
        self.press("ctrl-,");
        self.click(part);
    }

    /// Until the first note is there.
    fn open_notes(&mut self) {
        self.open_settings("settings notes");
        self.wait_for("the note", |window, _| {
            window.try_find(("more for note", 1usize)).is_some()
        });
    }

    /// For the first comment.
    fn click_remember(&mut self) {
        self.wait_until("the way to remember", Self::offers_to_remember);
        self.wait_for("its menu", |window, _| {
            window.try_find(("more for comment", 1usize)).is_some()
        });
        self.choose(("more for comment", 1usize), 1);
    }

    /// Whether that is in the menu of the first comment.
    fn offers_to_remember(&mut self) -> bool {
        self.on_screen(|review, cx| {
            let comments = review.comments(cx);
            comments.is_some_and(|comments| comments.offers_to_remember(1))
        })
    }

    /// Until an agent has to propose something.
    fn ask_to_remember(&mut self) {
        self.click_remember();
        self.wait_for("the request", |window, _| {
            window.try_find(("write note", 1usize)).is_some()
        });
    }

    /// As an agent does for the first comment.
    fn propose(&self, pattern: &str) {
        run_slow_work(|| {
            let proposal = Proposal {
                comment: 1,
                text: "Say it better".to_owned(),
                pattern: written(pattern, "*.txt"),
            };
            let mut notes = NoteStore::open(self.data.path()).unwrap();
            notes.propose(&proposal).unwrap();
        });
    }

    fn open_comments(&self, worktree: &TempDir) -> Vec<String> {
        run_slow_work(|| {
            let store = CommentStore::open(self.data.path()).unwrap();
            let open = store.read_open(&key_of(worktree)).unwrap();
            open.into_iter().map(|comment| comment.text).collect()
        })
    }

    fn shows(&mut self, id: &'static str) -> bool {
        self.cx.update(|window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
    }

    /// With what was saved in this data folder before.
    fn start_with(data: TempDir, cx: &'a mut TestAppContext) -> Self {
        Self::open_window(data, None, SETTINGS, cx)
    }

    fn open_window(
        data: TempDir,
        installation: Option<Installation>,
        settings: &str,
        cx: &'a mut TestAppContext,
    ) -> Self {
        // Git and the watch run on their own threads.
        cx.executor().allow_parking();
        cx.update(|cx| {
            init(cx);
            crate::review::bind_keys(cx);
            bind_keys(cx);
        });
        fs::write(data.path().join("settings.json"), settings).unwrap();
        let lock = claim_window(data.path()).unwrap().unwrap();
        let screen = ScreenThread::begin();
        let mut shell = None;
        let window = cx.open_window(size(px(1300.), px(850.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(lock, data.path().into(), installation, window, cx));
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

    fn ask_together(&self, first: &TempDir, second: &TempDir) {
        self.ask(WindowRequest {
            worktree: Some(first.path().to_owned()),
            together: vec![second.path().to_owned()],
            ..WindowRequest::default()
        });
    }

    fn open_together(&mut self, first: &TempDir, second: &TempDir) {
        self.ask_together(first, second);
        self.wait_until("both lists", |program| {
            program.tabs().len() == 2 && program.lists().len() == 2
        });
        self.wait_for("the start page", |window, _| {
            window.try_find("start-review").is_some()
        });
    }

    /// Of the reviews that are read.
    fn lists(&mut self) -> Vec<(Entity<ListedReview>, Option<Entity<SidePanel>>)> {
        self.cx.update(|_, cx| {
            let tabs = self.shell.read(cx).tabs.reviews().iter();
            tabs.filter_map(|open| open.review.read(cx).list(cx))
                .collect()
        })
    }

    /// What each review is together with others.
    fn titles(&mut self) -> Vec<Option<&'static str>> {
        let known = ["SHOP-7", "Search"];
        self.cx.update(|_, cx| {
            let tabs = self.shell.read(cx).tabs.reviews().iter();
            tabs.map(|open| {
                let title = &open.together.as_ref()?.title;
                Some(known.into_iter().find(|known| title == known).unwrap())
            })
            .collect()
        })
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

    /// The place of the web app in a review.
    fn open_pages(&mut self) {
        self.wait_until("the way to the pages", |program| program.shows("see pages"));
        self.click("see pages");
        self.wait_until("the pages", |program| program.shows("make pages"));
    }

    fn click(&mut self, id: impl Into<ElementId>) {
        self.cx.update(|window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        });
        self.cx.run_until_parked();
    }

    /// What is at this place in the menu with the rest.
    fn choose_for_notes(&mut self, place: usize) {
        self.choose("more for notes", place);
    }

    /// What is at this place in a menu, counted from 1.
    fn choose(&mut self, menu: impl Into<ElementId>, place: usize) {
        self.click(menu);
        for _ in 0..place {
            self.press("down");
        }
        self.press("enter");
    }

    /// One on the first line, and one about the whole pull request.
    fn save_discussions(&self, worktree: &TempDir) {
        let discussion = |about, link: &str| Discussion {
            about,
            is_resolved: false,
            messages: vec![Message {
                author: "kim".to_owned(),
                text: "Why?".to_owned(),
                link: link.to_owned(),
                written_at: SystemTime::now(),
            }],
        };
        let line = About::Lines(CommentPlace {
            path: "notes.txt".to_owned(),
            side: Side::New,
            line: 1,
            lines_above: 0,
            code: "on first".to_owned(),
        });
        run_slow_work(|| {
            let mut discussions = Discussions::open(self.data.path()).unwrap();
            let saved = [
                discussion(line, "https://a/1"),
                discussion(About::Everything, "https://a/2"),
            ];
            discussions
                .save(&key_of(worktree), Some("first"), &saved)
                .unwrap();
        });
    }

    fn start_pull_request_review(&self, worktree: &TempDir) {
        run_slow_work(|| {
            let mut store = CommentStore::open(self.data.path()).unwrap();
            let link = "https://example.com/pull/7";
            store
                .start_pull_request_review(&key_of(worktree), link)
                .unwrap();
        });
    }

    fn is_pull_request(&self, worktree: &TempDir) -> bool {
        run_slow_work(|| {
            let store = CommentStore::open(self.data.path()).unwrap();
            store.pull_request_of(&key_of(worktree)).unwrap().is_some()
        })
    }

    /// Null when the worktree has no open comments.
    fn count_held(&self, worktree: &TempDir) -> Option<usize> {
        run_slow_work(|| {
            let store = CommentStore::open(self.data.path()).unwrap();
            let counts = store.count_by_worktree().unwrap();
            Some(counts.get(&key_of(worktree))?.held)
        })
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

    fn shown_review(&mut self) -> Entity<Review> {
        self.cx.update(|_, cx| {
            let tabs = &self.shell.read(cx).tabs;
            tabs.reviews()[tabs.shown().unwrap()].review.clone()
        })
    }

    fn pull_requests(&mut self) -> Entity<PullRequestList> {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.read(cx).inbox.read(cx).pull_requests().clone())
    }

    fn count_to_review(&mut self) -> usize {
        let list = self.pull_requests();
        self.cx.update(|_, cx| list.read(cx).count_to_review())
    }

    /// In the inbox, as if a host answered them for the repository of the worktree.
    fn show_pull_requests(&mut self, worktree: &TempDir, open: Vec<ListedPullRequest>) {
        let list = self.pull_requests();
        let inbox = self.cx.update(|_, cx| self.shell.read(cx).inbox.clone());
        self.cx.update(|_, cx| {
            list.update(cx, |list, cx| list.show_read(worktree.path(), open, cx));
            inbox.update(cx, |inbox, cx| inbox.choose_pull_requests(cx));
        });
    }

    fn has(&mut self, id: impl Into<ElementId>) -> bool {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
    }

    fn on_screen<Answer>(&mut self, read: impl FnOnce(&Review, &App) -> Answer) -> Answer {
        self.cx.update(|_, cx| {
            let tabs = &self.shell.read(cx).tabs;
            let shown = &tabs.reviews()[tabs.shown().unwrap()];
            read(shown.review.read(cx), cx)
        })
    }

    /// The files of the group.
    fn shown_paths(&mut self) -> Vec<String> {
        self.on_screen(Review::shown_paths)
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

    fn reviewed_paths(&self) -> Vec<String> {
        run_slow_work(|| {
            let database = Connection::open(self.data.path().join("offleash.db")).unwrap();
            let mut paths = database.prepare("SELECT path FROM reviewed_files").unwrap();
            let paths = paths.query_map([], |row| row.get(0)).unwrap();
            paths.collect::<rusqlite::Result<_>>().unwrap()
        })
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
            .map(|comment| {
                let place = comment.about.lines().unwrap();
                (place.path.clone(), place.line, comment.text)
            })
            .collect()
    }

    /// As an AI tool does.
    fn answer_comment(&self, worktree: &TempDir) {
        run_slow_work(|| {
            let mut store = CommentStore::open(self.data.path()).unwrap();
            let key = key_of(worktree);
            let id = store.read(&key).unwrap()[0].id;
            store
                .resolve(&key, id, &NewAnswer::new("Done", false))
                .unwrap();
        });
    }

    /// The branches, and which one was on screen.
    fn saved_tabs(&self) -> (Vec<String>, Option<usize>) {
        let saved = run_slow_work(|| OpenTabs::open(self.data.path()).unwrap().read().unwrap());
        let branches = saved.tabs.into_iter().filter_map(|tab| tab.branch);
        (branches.collect(), saved.shown)
    }

    fn shown_tab(&mut self) -> Option<usize> {
        self.cx.update(|_, cx| self.shell.read(cx).tabs.shown())
    }

    fn tabs(&mut self) -> Vec<String> {
        self.cx.update(|_, cx| {
            let tabs = self.shell.read(cx).tabs.reviews().iter();
            tabs.map(|open| open.review.read(cx).name().to_string())
                .collect()
        })
    }
}

/// A data folder where these worktrees were open, each with its branch.
fn data_with_tabs(open: &[(&TempDir, &str)], shown: usize) -> TempDir {
    let data = TempDir::new().unwrap();
    let tabs = open.iter().map(|(folder, branch)| SavedTab {
        together: None,
        folder: folder.path().to_owned(),
        branch: Some((*branch).to_owned()),
        is_checked_out: true,
        base: "main".to_owned(),
    });
    let saved = SavedTabs {
        tabs: tabs.collect(),
        shown: Some(shown),
    };
    run_slow_work(|| {
        let mut store = OpenTabs::open(data.path()).unwrap();
        store.save(&saved).unwrap();
    });
    data
}

/// With one changed line, compared with `main`.
/// Of someone else, into `main`.
fn pull_request(number: u64) -> PullRequest {
    PullRequest {
        number,
        title: format!("Change {number}"),
        link: format!("https://example.com/pull/{number}"),
        author: "Sam".to_owned(),
        is_mine: false,
        stage: Stage::Open,
        branch: format!("change-{number}"),
        is_from_copy: false,
        target: "main".to_owned(),
        head_commit: String::new(),
        fetched_as: Some(format!("refs/pull/{number}/head")),
        checks: ChecksState::Passed,
        is_approved: false,
        approved_by: vec!["Kim".to_owned()],
        changes_wanted_by: Vec::new(),
        comments: CommentCount::Open(2),
        updated_at: SystemTime::UNIX_EPOCH,
        read_at: SystemTime::UNIX_EPOCH,
    }
}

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
