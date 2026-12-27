mod repository;

use std::fs;
use std::net::TcpStream;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use offleash_core::rendering::RenderingError;
use offleash_core::rendering::web::{PagesAnswer, WebApps, find_web_app};
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::trust::Trust;
use offleash_core::version::{Compared, Version};
use serde_json::{Value, json};
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

/// The system stops them just after it was asked.
const LONGEST_STOP: Duration = Duration::from_secs(5);

/// Git is on every PC that runs the tests, and it can also be a server. As a browser it writes what it was asked.
#[test]
fn both_versions_run_at_the_same_address() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let settings = settings_with(&app_in(root));
    let mut apps = WebApps::new(data.path().to_owned());

    let pages = render(&mut apps, root, &settings, Some(Trust::NotGiven)).unwrap();

    let PagesAnswer::Rendered(pages) = pages else {
        panic!("it needs no more trust");
    };
    let names: Vec<&str> = pages.iter().map(|page| page.page.as_str()).collect();
    assert_eq!(names, ["/", "/settings"]);
    let rendered = &pages[1].rendered;
    let asked = |picture: &Option<_>| {
        let picture: &offleash_core::previews::Picture = picture.as_ref().unwrap();
        let text = String::from_utf8(picture.content.clone()).unwrap();
        let (address, server) = text.trim().split_once(' ').unwrap();
        assert_eq!(address, "http://localhost:5173/settings");
        server.to_owned()
    };
    let servers = [asked(&rendered.before), asked(&rendered.now)];
    assert_ne!(servers[0], servers[1]);
    assert!(
        servers
            .iter()
            .all(|server| TcpStream::connect(server).is_ok())
    );
    assert_eq!(read_copies(data.path(), "web/page.txt"), ["new", "old"]);

    apps.stop();
    let is_stopped = |server: &String| TcpStream::connect(server).is_err();
    wait_until(|| servers.iter().all(is_stopped));
}

#[test]
fn a_server_that_stopped_by_itself_starts_again() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let stop = data.path().join("stop");
    let path = stop.to_string_lossy().replace('\\', "/");
    let serve = format!(
        "alias.serve=!f() {{ \"$(git --exec-path)/git-daemon\" --listen=127.0.0.1 --port=$1 & \
         until [ -e '{path}' ]; do sleep 0.1; done; kill $!; }}; f"
    );
    let mut app = app_in(root);
    app["start"] = json!(["git", "-c", serve, "serve", "{port}"]);
    let settings = settings_with(&app);
    let mut apps = WebApps::new(data.path().to_owned());
    let mut find_server = || {
        let pages = render(&mut apps, root, &settings, Some(Trust::NotGiven)).unwrap();
        server_of(&pages)
    };
    let first = find_server();
    assert_eq!(find_server(), first);

    fs::write(&stop, "").unwrap();
    wait_until(|| TcpStream::connect(&first).is_err());
    fs::remove_file(&stop).unwrap();

    wait_until(|| find_server() != first);
}

#[test]
fn packages_are_only_installed_again_after_a_change_in_them() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let settings = settings_with(&app_in(root));
    let look = |times: usize| {
        // As if Offleash was started again.
        let mut apps = WebApps::new(data.path().to_owned());
        render(&mut apps, root, &settings, Some(Trust::NotGiven)).unwrap();
        let expected = "installed\n".repeat(times);
        assert_eq!(
            read_copies(data.path(), "web/node_modules/log.txt"),
            ["installed\n", expected.as_str()]
        );
    };

    look(1);
    fs::write(root.join("web/page.txt"), "newer").unwrap();
    look(1);
    fs::write(root.join("web/package.json"), "other").unwrap();
    look(2);
}

#[test]
fn an_app_starts_only_after_a_yes_and_tells_why_it_stopped() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let mut app = app_in(root);
    app["start"] = json!(["git", "not-a-command"]);
    let settings = settings_with(&app);
    let mut apps = WebApps::new(data.path().to_owned());

    let answer = render(&mut apps, root, &settings, None);
    assert!(matches!(
        answer,
        Ok(PagesAnswer::NeedsTrust(Trust::NotGiven))
    ));
    assert!(!data.path().join("web").exists());

    let answer = render(&mut apps, root, &settings, Some(Trust::NotGiven));
    let Err(RenderingError::Failed(program, reason)) = answer else {
        panic!("it can't start");
    };
    assert_eq!(program, "git");
    assert!(reason.contains("not-a-command"), "{reason}");
}

#[test]
fn an_app_belongs_to_its_repository() {
    let (worktree, other) = (worktree_with_an_app(), worktree_with_one_commit());
    let settings = settings_with(&app_in(worktree.path()));
    let find = |root| find_web_app(root, &settings.rendering).unwrap();

    assert_eq!(find(worktree.path()).unwrap().pages, ["/", "/settings"]);
    assert!(find(other.path()).is_none());
}

fn wait_until(mut is_so: impl FnMut() -> bool) {
    let started = Instant::now();
    while !is_so() {
        assert!(started.elapsed() < LONGEST_STOP, "a server goes on");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Where the browser was sent for the first page of the version now.
fn server_of(pages: &PagesAnswer) -> String {
    let PagesAnswer::Rendered(pages) = pages else {
        panic!("it needs no more trust");
    };
    let picture = pages[0].rendered.now.as_ref().unwrap();
    let text = String::from_utf8(picture.content.clone()).unwrap();
    text.trim().split_once(' ').unwrap().1.to_owned()
}

fn worktree_with_an_app() -> TempDir {
    let worktree = worktree_with_one_commit();
    let root = worktree.path();
    fs::create_dir(root.join("web")).unwrap();
    fs::write(root.join("web/page.txt"), "old").unwrap();
    fs::write(root.join("web/package.json"), "packages").unwrap();
    commit(root);
    run_git(root, &["switch", "--quiet", "--create", "work"]);
    fs::write(root.join("web/page.txt"), "new").unwrap();
    worktree
}

fn app_in(root: &Path) -> Value {
    let install = "alias.install=!mkdir -p node_modules && echo installed >> node_modules/log.txt";
    json!({
        "repository": root,
        "folder": "web",
        "install": ["git", "-c", install, "install"],
        "installWhenChanged": ["package.json"],
        "start": ["git", "daemon", "--listen=127.0.0.1", "--port={port}"],
        "environment": {},
        "address": "http://localhost:5173",
        "pages": ["/", "/settings"],
    })
}

fn settings_with(app: &Value) -> Settings {
    let data = TempDir::new().unwrap();
    let look = "alias.look=!f() { echo \"$2 $3\" > \"$1\"; }; f";
    let own = json!({ "rendering": { "web": {
        "browsers": ["git"],
        "pictureArguments": ["-c", look, "look", "{picture}", "{address}", "{server}"],
        "apps": [app],
    } } });
    fs::write(data.path().join("settings.json"), own.to_string()).unwrap();
    SettingsFile::in_folder(data.path()).read().unwrap()
}

fn render(
    apps: &mut WebApps,
    root: &Path,
    settings: &Settings,
    allowed: Option<Trust>,
) -> Result<PagesAnswer, RenderingError> {
    let version = Version::Worktree;
    let code = Compared {
        root,
        version: &version,
        base: "main",
    };
    let app = &settings.rendering.web.apps[0];
    apps.render(code, app, &settings.rendering, allowed)
}

/// Of the version before and the one now, in the order of the alphabet.
fn read_copies(data_folder: &Path, path: &str) -> Vec<String> {
    let app = fs::read_dir(data_folder.join("web")).unwrap().next();
    let app = app.unwrap().unwrap().path();
    let read = |version| fs::read_to_string(app.join(version).join(path)).unwrap();
    let mut texts = ["before", "now"].map(read).to_vec();
    texts.sort();
    texts
}
