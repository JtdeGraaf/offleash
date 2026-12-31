//! These need a browser that is on this PC, as the pull request checks have.

mod repository;

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};
use std::{env, fs, process, thread};

use offleash_core::comments::Side;
use offleash_core::running::RunningError;
use offleash_core::running::progress::{Sides, Step, Working};
use offleash_core::settings::{Settings, SettingsFile, WebApp};
use offleash_core::trust::Trust;
use offleash_core::version::{Compared, Version};
use offleash_core::web_apps::acting::Action;
use offleash_core::web_apps::deployed::{DeployedCommit, find_deployed_commit};
use offleash_core::web_apps::live::{Listener, LiveEvent, LivePage};
use offleash_core::web_apps::looking::{Looked, Looking, NotReady, Until, Waiting};
use offleash_core::web_apps::{
    AppInReview, AskedPage, LiveAnswer, PageProblem, PagesAnswer, TestAnswer, UsedBy, WebApps,
    find_same_app, find_web_apps, first_to_look_at, look_at,
};
use serde_json::{Value, json};
use tempfile::TempDir;

use repository::{commit, run_git, run_git_with_input, worktree_with_one_commit};

/// The system stops them just after it was asked.
const LONGEST_STOP: Duration = Duration::from_secs(5);

/// A small PC is too busy to answer in time when every test has browsers at once.
static ONE_TEST: Mutex<()> = Mutex::new(());

const ALLOWED: Option<Trust> = Some(Trust::NotGiven);

const PORT: &str = "TEST_PORT";

/// Not a test, but the web app of the tests. It shows `tall.txt` at `/tall`, or else `page.txt`. `/gone` is an error,
/// `/never` never answers, and `/stop` stops it.
#[test]
#[ignore = "the tests start it themselves"]
fn serve() {
    let Ok(port) = env::var(PORT) else {
        return;
    };
    fs::write("node_modules/port.txt", &port).unwrap();
    let server = TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
    for visitor in server.incoming() {
        thread::spawn(|| answer(visitor.unwrap()));
    }
}

fn answer(mut visitor: TcpStream) {
    let lines = BufReader::new(visitor.try_clone().unwrap()).lines();
    let asked: Vec<String> = lines
        .map_while(Result::ok)
        .take_while(|line| !line.is_empty())
        .collect();
    let asked = asked.join("\n").to_lowercase();
    if asked.starts_with("get /stop ") {
        process::exit(0);
    }
    if asked.starts_with("get /never ") {
        thread::sleep(Duration::from_secs(600));
    }
    let is_right = asked.contains("host: localhost:5173");
    let name = asked.split([' ', '/']).nth(2).unwrap_or_default();
    let page = fs::read_to_string(format!("{name}.txt"));
    let page = page.unwrap_or_else(|_| fs::read_to_string("page.txt").unwrap());
    let page = if is_right { &page } else { "another address" };
    let status = if name == "gone" {
        "404 Not Found"
    } else {
        "200 OK"
    };
    // The browser can be gone already.
    let _ = write!(
        visitor,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
}

#[test]
fn both_versions_run_at_the_same_address() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let settings = settings_with(&app_in(root));
    let mut apps = WebApps::new(data.path().to_owned());

    let pages = render(&mut apps, root, &settings, Some(Trust::NotGiven)).unwrap();

    let PagesAnswer::Rendered(pages, _) = pages else {
        panic!("it needs no more trust");
    };
    let names: Vec<&str> = pages.iter().map(|page| page.page.as_str()).collect();
    assert_eq!(names, ["/", "/settings"]);
    assert!(pages.iter().all(|page| !page.rendered.looks_the_same()));
    let servers = servers_in(data.path());
    assert_ne!(servers[0], servers[1]);
    assert!(
        servers
            .iter()
            .all(|server| TcpStream::connect(server).is_ok())
    );
    assert_eq!(read_copies(data.path(), "web/page.txt"), ["new", "old"]);

    apps.stop(UsedBy::Review(1));
    let is_stopped = |server: &String| TcpStream::connect(server).is_err();
    wait_until(|| servers.iter().all(is_stopped));
}

#[test]
fn an_app_runs_for_one_review_at_a_time() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let beside = data.path().join("beside");
    let add = ["worktree", "add", "--quiet", "-b", "more", "--"];
    run_git(root, &[&add[..], &[beside.to_str().unwrap()]].concat());
    fs::write(beside.join("web/page.txt"), "other").unwrap();
    let settings = settings_with(&app_in(root));
    let (first, second) = (UsedBy::Review(1), UsedBy::Review(2));
    let mut apps = WebApps::new(data.path().to_owned());
    let allowed = Some(Trust::NotGiven);
    let page = AskedPage {
        page: "/".to_owned(),
        sharpness: 1.,
    };
    let (before, _) = mpsc::channel();
    let (now, events) = mpsc::channel();
    // The test can be over.
    let listeners: Sides<Listener> = Sides {
        before: Box::new(move |event| before.send(event).unwrap_or_default()),
        now: Box::new(move |event| now.send(event).unwrap_or_default()),
    };
    let turn = ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner);
    let opened = apps.open_live(
        app_in_review(first, root, &settings, allowed),
        &page,
        listeners,
    );
    drop(turn);
    assert!(matches!(opened, Ok(LiveAnswer::Opened(_))));
    assert_eq!(read_copies(data.path(), "web/page.txt"), ["new", "old"]);
    let lost = servers_in(data.path());

    render_for(second, &mut apps, &beside, &settings, allowed).unwrap();

    assert_eq!(read_copies(data.path(), "web/page.txt"), ["old", "other"]);
    let mut events = events.iter();
    assert!(events.any(|event| matches!(event, LiveEvent::Ended)));
    let servers = servers_in(data.path());

    wait_until(|| {
        lost.iter()
            .all(|server| TcpStream::connect(server).is_err())
    });
    apps.stop(first);
    let is_running = |server: &String| TcpStream::connect(server).is_ok();
    assert!(servers.iter().all(is_running));
}

#[test]
fn a_page_tells_why_its_picture_can_be_of_something_else() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let write = |name: &str, page: &str| fs::write(root.join("web").join(name), page).unwrap();
    write(
        "cart.txt",
        "<script>location.replace('/login?next=cart')</script>",
    );
    write("account.txt", "<input type='password'>");
    write("broken.txt", "<script>throw new Error('no cart')</script>");
    write(
        "fine.txt",
        "<script>history.replaceState(null, '', '/fine/?tab=1')</script>",
    );
    commit(root);
    run_git(root, &["branch", "--force", "main"]);
    write("fine.txt", "<script>throw 'only now'</script>");
    let mut app = app_in(root);
    app["pages"] = json!(["/cart", "/gone", "/account", "/broken", "/fine"]);
    let mut apps = WebApps::new(data.path().to_owned());

    let settings = settings_with(&app);
    let pages = render(&mut apps, root, &settings, Some(Trust::NotGiven)).unwrap();

    let PagesAnswer::Rendered(pages, _) = pages else {
        panic!("it needs no more trust");
    };
    let both = |problem: PageProblem| (Some(problem.clone()), Some(problem));
    let problems = pages
        .into_iter()
        .map(|page| (page.problems.before, page.problems.now));
    assert_eq!(
        problems.collect::<Vec<_>>(),
        [
            both(PageProblem::WentTo("/login".to_owned())),
            both(PageProblem::Status(404)),
            both(PageProblem::AsksToSignIn),
            both(PageProblem::Error("Error: no cart".to_owned())),
            (None, Some(PageProblem::Error("only now".to_owned()))),
        ]
    );
}

#[test]
fn a_page_that_is_never_ready_does_not_hide_the_others() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let mut app = app_in(root);
    app["pages"] = json!(["/never", "/"]);
    let mut settings = settings_with(&app);
    settings.rendering.longest_seconds = 15;
    let mut apps = WebApps::new(data.path().to_owned());

    let pages = render(&mut apps, root, &settings, Some(Trust::NotGiven)).unwrap();

    let PagesAnswer::Rendered(pages, _) = pages else {
        panic!("it needs no more trust");
    };
    let never = Some(PageProblem::NeverReady(15));
    assert!(pages[0].rendered.now.is_none());
    assert_eq!(pages[0].problems.before, never);
    assert_eq!(pages[0].problems.now, never);
    assert!(pages[1].rendered.now.is_some());
    assert_eq!(pages[1].problems.now, None);
}

#[test]
fn a_whole_page_is_compared() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let write = |end: &str| {
        let write = |name: &str, page: &str| {
            fs::write(root.join("web").join(name), page.replace("{end}", end)).unwrap();
        };
        write("tall.txt", "<body><p style='height: 3000px'>Top</p>{end}");
        write(
            "inside.txt",
            "<div style='height: 100vh; overflow: auto'><p style='height: 3000px'>Top</p>{end}</div>",
        );
        // The end only appears after scrolling to it, and the line at the top never stops moving.
        write(
            "later.txt",
            "<style>@keyframes turn { to { rotate: 360deg } }</style>
             <hr style='width: 90px; animation: turn 1s infinite'><p style='height: 3000px'>Top</p>
             <b id=mark>End</b><i id=late hidden>{end}</i>
             <script>
               new IntersectionObserver(([seen]) => { if (seen.isIntersecting) late.hidden = false }).observe(mark)
             </script>",
        );
    };
    write("old");
    commit(root);
    run_git(root, &["branch", "--force", "main"]);
    let mut app = app_in(root);
    app["pages"] = json!(["/tall", "/inside", "/later"]);
    let settings = settings_with(&app);
    let mut apps = WebApps::new(data.path().to_owned());
    let mut look = || {
        let pages = render(&mut apps, root, &settings, Some(Trust::NotGiven)).unwrap();
        let PagesAnswer::Rendered(pages, _) = pages else {
            panic!("it needs no more trust");
        };
        let pages = pages.into_iter();
        let tops = pages.map(|page| (!page.rendered.looks_the_same()).then_some(page.top));
        tops.collect::<Vec<_>>()
    };

    write("new");
    let tops = look();
    let is_low = |top: &Option<usize>| top.is_some_and(|top| (2500..3000).contains(&top));
    assert!(tops.iter().all(is_low), "{tops:?}");

    write("old<!-- nobody sees this -->");
    assert_eq!(look(), [None; 3]);
}

#[test]
fn a_server_that_stopped_by_itself_starts_again() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let settings = settings_with(&app_in(root));
    let mut apps = WebApps::new(data.path().to_owned());
    let mut find_servers = || {
        render(&mut apps, root, &settings, Some(Trust::NotGiven)).unwrap();
        servers_in(data.path())
    };
    let first = find_servers();
    assert_eq!(find_servers(), first);

    for server in &first {
        let mut visitor = TcpStream::connect(server).unwrap();
        visitor.write_all(b"GET /stop HTTP/1.1\r\n\r\n").unwrap();
        wait_until(|| TcpStream::connect(server).is_err());
    }

    // At the same address, so pages that are open still find them.
    let second = find_servers();
    assert_eq!(second, first);
    for server in &second {
        TcpStream::connect(server).unwrap();
    }
}

#[test]
fn open_pages_get_the_code_as_it_is_now_unless_another_review_runs() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let settings = settings_with(&app_in(root));
    let mut apps = WebApps::new(data.path().to_owned());
    let allowed = Some(Trust::NotGiven);
    render(&mut apps, root, &settings, allowed).unwrap();
    let page = root.join("web/page.txt");

    fs::write(&page, "newer").unwrap();
    let mut update = |number, allowed| {
        let review = app_in_review(UsedBy::Review(number), root, &settings, allowed);
        apps.update_live(review, false).unwrap()
    };
    assert_eq!(update(1, allowed), None);
    assert_eq!(read_copies(data.path(), "web/page.txt"), ["newer", "old"]);

    fs::write(&page, "of another review").unwrap();
    assert_eq!(update(2, allowed), None);
    assert_eq!(read_copies(data.path(), "web/page.txt"), ["newer", "old"]);
}

#[test]
fn new_code_of_someone_else_does_not_run_before_a_yes() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let settings = settings_with(&app_in(root));
    let mut apps = WebApps::new(data.path().to_owned());
    let allowed = Some(Trust::NotGiven);
    render(&mut apps, root, &settings, allowed).unwrap();

    fs::write(root.join("web/page.txt"), "of someone else").unwrap();
    commit(root);
    let author = "--author=Someone Else <else@example.com>";
    let amend = ["commit", "--quiet", "--amend", "--no-edit", author];
    run_git_with_input(root, &amend, "");
    let review = app_in_review(UsedBy::Review(1), root, &settings, allowed);
    let missing = apps.update_live(review, true).unwrap();

    assert_eq!(missing, Some(Trust::WorkOfOthers));
    assert_eq!(read_copies(data.path(), "web/page.txt"), ["new", "old"]);
}

#[test]
fn an_app_starts_again_with_new_code_when_the_user_asks_for_it() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let settings = settings_with(&app_in(root));
    let mut apps = WebApps::new(data.path().to_owned());
    let allowed = Some(Trust::NotGiven);
    render(&mut apps, root, &settings, allowed).unwrap();
    // The app writes it when it starts.
    let port_file = || {
        let app = fs::read_dir(data.path().join("web")).unwrap().next();
        app.unwrap()
            .unwrap()
            .path()
            .join("now/web/node_modules/port.txt")
    };
    let mut starts_after = |file: &str, may_restart| {
        fs::write(port_file(), "").unwrap();
        fs::write(root.join("web").join(file), "newer").unwrap();
        let review = app_in_review(UsedBy::Review(1), root, &settings, allowed);
        apps.update_live(review, may_restart).unwrap();
        !fs::read_to_string(port_file()).unwrap().is_empty()
    };

    assert!(!starts_after("server.js", false));
    assert!(starts_after("page.txt", true));
    // A server for developing reads this one again by itself.
    assert!(!starts_after("look.css", true));
}

#[test]
fn a_stopped_install_is_done_again() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let mut app = app_in(root);
    let install = "alias.install=!mkdir -p node_modules && echo installed >> node_modules/log.txt && ! grep -q broken package.json";
    app["install"] = json!(["git", "-c", install, "install"]);
    let settings = settings_with(&app);
    let mut apps = WebApps::new(data.path().to_owned());
    let allowed = Some(Trust::NotGiven);
    let mut look = || render(&mut apps, root, &settings, allowed);

    look().unwrap();
    fs::write(root.join("web/package.json"), "broken").unwrap();
    assert!(matches!(look(), Err(RunningError::Failed(..))));
    fs::write(root.join("web/package.json"), "packages").unwrap();
    look().unwrap();

    assert_eq!(
        read_copies(data.path(), "web/node_modules/log.txt"),
        ["installed\n", "installed\ninstalled\ninstalled\n"]
    );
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
    let Err(RunningError::Failed(program, reason)) = answer else {
        panic!("it can't start");
    };
    assert_eq!(program, "git");
    assert!(reason.contains("not-a-command"), "{reason}");
}

#[test]
fn both_versions_get_the_next_browser_when_the_first_does_not_answer() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let mut settings = settings_with(&app_in(root));
    let web = &mut settings.rendering.web;
    // It stops right away, because it knows nothing of what a browser is asked.
    web.browsers.insert(0, "git".to_owned());
    let mut apps = WebApps::new(data.path().to_owned());
    let allowed = Some(Trust::NotGiven);
    let page = AskedPage {
        page: "/".to_owned(),
        sharpness: 1.,
    };
    let (sender, events) = mpsc::channel();
    let listen = || -> Listener {
        let sender = sender.clone();
        // The test can be over.
        Box::new(move |event| sender.send(event).unwrap_or_default())
    };
    let listeners = Sides {
        before: listen(),
        now: listen(),
    };

    let turn = ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner);
    let review = app_in_review(UsedBy::Review(1), root, &settings, allowed);
    let opened = apps.open_live(review, &page, listeners);
    drop(turn);

    let Ok(LiveAnswer::Opened(sides)) = opened else {
        panic!("the next browser works");
    };
    assert!(sides.before.is_some() && sides.now.is_some());
    let has_ended = |event| matches!(event, LiveEvent::Ended);
    assert!(!events.try_iter().any(has_ended));
    let instead = apps.browser_used_instead().unwrap();
    assert_eq!(instead.wanted, "git");
    assert!(
        instead.reason.contains("stopped by itself"),
        "{}",
        instead.reason
    );
    drop(sides);

    let pages = render(&mut apps, root, &settings, allowed).unwrap();
    assert!(matches!(pages, PagesAnswer::Rendered(pages, _) if pages.len() == 2));
}

#[test]
fn a_page_that_takes_long_is_no_reason_for_another_browser() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let mut settings = settings_with(&app_in(root));
    settings.rendering.longest_seconds = 8;
    let mut apps = WebApps::new(data.path().to_owned());
    let page = AskedPage {
        page: "/never".to_owned(),
        sharpness: 1.,
    };
    let listeners: Sides<Listener> = Sides {
        before: Box::new(|_| {}),
        now: Box::new(|_| {}),
    };
    let _turn = ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner);

    let review = app_in_review(UsedBy::Review(1), root, &settings, ALLOWED);
    let opened = apps.open_live(review, &page, listeners);

    let problem = opened.err().unwrap().to_string();
    assert!(problem.contains("no answer to Page.navigate"), "{problem}");
    assert_eq!(apps.browser_used_instead(), None);
}

/// The version with the changes, with this page.
fn open_page(page: &str, use_it: impl FnOnce(&LivePage)) {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    fs::write(root.join("web/page.txt"), page).unwrap();
    let settings = settings_with(&app_in(root));
    let mut apps = WebApps::new(data.path().to_owned());
    let _turn = ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner);
    let listeners: Sides<Listener> = Sides {
        before: Box::new(|_| {}),
        now: Box::new(|_| {}),
    };
    let review = app_in_review(UsedBy::Review(1), root, &settings, Some(Trust::NotGiven));
    let asked = AskedPage {
        page: "/".to_owned(),
        sharpness: 1.,
    };
    let opened = apps.open_live(review, &asked, listeners).unwrap();
    let LiveAnswer::Opened(Sides { now: Some(now), .. }) = opened else {
        panic!("it opens");
    };
    use_it(&now);
}

fn look(page: &LivePage, looking: &Looking) -> Looked {
    page.look(looking).expect("the page asks nothing")
}

fn read(page: &LivePage) -> String {
    look(page, &Looking::default()).read.text
}

fn click(on: &str) -> Action {
    Action::Click { on: on.to_owned() }
}

#[test]
fn an_agent_uses_a_page_by_the_text_on_it() {
    let page = "<button onclick=\"told.textContent = 'Hi ' + who.value + ' from ' + city.value\">Greet</button>\
        <label>Name <input id=who></label><select aria-label=City id=city><option>Oslo<option>Rome</select>\
        <label for=size>Size</label><input id=size>\
        <button>Same</button><button>Same</button><p id=told></p>";
    open_page(page, |now| {
        now.act(&click("Name")).unwrap();
        now.act(&Action::Type("Ada".to_owned())).unwrap();
        let choose = |option: &str| Action::Choose {
            on: "city".to_owned(),
            option: option.to_owned(),
        };
        now.act(&choose("Rome")).unwrap();
        assert!(now.act(&choose("Paris")).is_err());
        assert!(now.act(&click("button \"greet\"")).unwrap().is_some());
        assert!(read(now).contains("Hi Ada from Rome"));
        // The label and the field are one thing.
        now.act(&click("Size")).unwrap();
        now.act(&Action::Paste("large one".to_owned())).unwrap();
        now.act(&Action::Press("2".to_owned())).unwrap();
        let text = read(now);
        assert!(
            text.contains("[textbox] Size = \"large one2\" (focused)"),
            "{text}"
        );

        let problem = now.act(&click("Nothing")).unwrap_err();
        assert!(problem.contains("no \"Nothing\""), "{problem}");
        now.act(&click("#told")).unwrap();
    });
}

#[test]
fn an_agent_gets_an_id_for_each_of_the_same_buttons() {
    let page = "<ul><li>Shoes <button onclick=\"told.textContent = 'no shoes'\">Delete</button></li>\
        <li>Hat <button onclick=\"told.textContent = 'no hat'\">Delete</button></li></ul>\
        <div style='cursor: pointer' onclick=\"told.textContent = 'opened'\">More</div><p id=told></p>";
    open_page(page, |now| {
        let problem = now.act(&click("Delete")).unwrap_err();
        assert!(problem.contains("there are 2 of \"Delete\""), "{problem}");
        let id_of = |text: &str, name: &str| {
            let line = text.lines().find(|line| line.contains(name)).unwrap();
            line.split(' ').next().unwrap().to_owned()
        };
        now.act(&click(&id_of(&problem, "Hat"))).unwrap();
        assert!(read(now).contains("no hat"));

        let list = |within: Option<&str>| {
            let looking = Looking {
                within: within.map(ToOwned::to_owned),
                lists_elements: true,
                wait_for: None,
            };
            look(now, &looking).read
        };
        let all = list(None).text;
        assert_eq!(all.lines().count(), 3, "{all}");
        now.act(&click(&id_of(&all, "More"))).unwrap();
        assert!(read(now).contains("opened"));
        assert_eq!(list(Some("ul")).text.lines().count(), 2);
        assert!(list(Some("#none")).is_missing);
    });
}

#[test]
fn a_field_that_reads_keys_gets_every_key() {
    // Just as date fields of some libraries, it only takes digits, and only from keys.
    let page = "<label>Date <input id=date></label><button id=search disabled>Find</button><script>\
        date.addEventListener('keydown', (event) => {\
          event.preventDefault();\
          if (!/^[0-9]$/.test(event.key) || event.code !== 'Digit' + event.key) return;\
          const all = date.value.replaceAll('-', '') + event.key;\
          date.value = [all.slice(0, 4), all.slice(4, 6), all.slice(6)].filter(Boolean).join('-');\
          search.disabled = all.length < 8\
        })</script>";
    open_page(page, |now| {
        assert!(read(now).contains("[button] Find (disabled)"));
        now.act(&click("Date")).unwrap();
        now.act(&Action::Type("20200101".to_owned())).unwrap();
        let text = read(now);
        assert!(
            text.starts_with("[textbox] Date = \"2020-01-01\""),
            "{text}"
        );
        assert!(text.ends_with("[button] Find"), "{text}");
    });
}

#[test]
fn a_list_that_a_page_draws_itself_has_one_name() {
    // The frame around it has the label for a second time, which nobody sees.
    let page = "<label id=l>Size</label><div role=combobox tabindex=0 aria-labelledby='l v' id=v onclick='told.textContent = 1'>Ten</div>\
        <fieldset><legend><span style='opacity: 0'>Size</span></legend></fieldset><p id=told></p>";
    open_page(page, |now| {
        assert_eq!(read(now), "[combobox] Size = \"Ten\"");
        now.act(&click("Size")).unwrap();
        assert!(read(now).ends_with('1'));
    });
}

#[test]
fn an_agent_never_reads_a_password() {
    let page = "<input type=password aria-label=Password value=very-secret><input aria-label=Code autocomplete=one-time-code value=1234>\
        <input type=checkbox aria-label=Stay checked>";
    open_page(page, |now| {
        let expected =
            "[password] Password = (filled in)\n[textbox] Code = (filled in)\n[checkbox] Stay = on";
        assert_eq!(read(now), expected);
    });
}

#[test]
fn an_agent_reads_a_dialog_without_the_page_behind_it() {
    let page = "<p>Behind</p><button onclick='sure.showModal()'>Open</button><button disabled style='pointer-events: none'>Buy</button>\
        <dialog id=sure><p id=rows>One</p><button onclick=\"rows.textContent = 'Two'\">Next</button></dialog>";
    open_page(page, |now| {
        let problem = now.act(&click("Buy")).unwrap_err();
        assert_eq!(problem, "\"Buy\" is disabled");
        now.act(&click("Open")).unwrap();
        now.act(&click("Next")).unwrap();

        let front = look(now, &Looking::default()).read;
        assert!(front.hides_page);
        assert_eq!(front.text, "Two\n[button] Next (focused)");
        let problem = now.act(&click("Behind")).unwrap_err();
        assert!(problem.contains("lies over \"Behind\": <"), "{problem}");
    });
}

#[test]
fn an_agent_waits_for_a_page_without_a_pause() {
    let page = "<button onclick=\"told.textContent = 'Loading'; \
        setTimeout(() => fetch('/slow').then(() => told.textContent = 'Paid'), 300)\">Pay</button>\
        <button onclick='confirm(\"Sure?\")'>Ask</button><p id=told></p>";
    open_page(page, |now| {
        let wait = |until: Until| {
            let wait_for = Waiting {
                until,
                longest_seconds: 2,
            };
            let looking = Looking {
                wait_for: Some(wait_for),
                ..Looking::default()
            };
            look(now, &looking)
        };
        now.act(&click("Pay")).unwrap();
        assert!(read(now).contains("Paid"));
        now.act(&click("Pay")).unwrap();
        let gone = wait(Until::IsGone("loading".to_owned()));
        assert!(gone.not_ready.is_none() && gone.read.text.contains("Paid"));
        let shown = wait(Until::Shows("Refunded".to_owned()));
        let expected = NotReady::Waited(Until::Shows("Refunded".to_owned()), 2);
        assert_eq!(shown.not_ready, Some(expected));

        // The page does nothing until the user answers, and then nobody may wait for it.
        now.act(&click("Ask")).unwrap();
        assert_eq!(now.look(&Looking::default()), None);
        now.answerer().answer(false);
    });
}

#[test]
fn an_app_belongs_to_its_repository() {
    let (worktree, other) = (worktree_with_an_app(), worktree_with_one_commit());
    let settings = settings_with(&app_in(worktree.path()));
    let find = |root| find_web_apps(root, &settings.rendering.web).unwrap();

    assert_eq!(find(worktree.path())[0].pages, ["/", "/settings"]);
    assert!(find(other.path()).is_empty());
}

#[test]
fn the_first_app_with_a_change_is_shown_first() {
    let settings = settings_with(&app_in(Path::new("/shop")));
    let app = |folder: &str| WebApp {
        folder: folder.to_owned(),
        ..settings.rendering.web.apps[0].clone()
    };
    let apps = [app("web"), app("admin")];
    let folder_for = |changed: &[&str]| first_to_look_at(&apps, changed).unwrap().folder;

    assert_eq!(folder_for(&["server/main.rs", "admin/page.tsx"]), "admin");
    assert_eq!(folder_for(&["admin/page.tsx", "web/page.tsx"]), "web");
    assert_eq!(folder_for(&["server/main.rs"]), "web");
    assert!(first_to_look_at(&[], &["web/page.tsx"]).is_none());
}

#[test]
fn packages_of_the_same_repository_are_built_again_after_a_change_in_them() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    fs::write(root.join("web/library.txt"), "1").unwrap();
    let mut app = app_in(root);
    let build = "alias.build=!mkdir -p built && echo built >> built/log.txt";
    app["build"] = json!(["git", "-c", build, "build"]);
    app["buildWhenChanged"] = json!(["library.txt"]);
    app["builtFolders"] = json!(["built"]);
    let settings = settings_with(&app);
    let allowed = Some(Trust::NotGiven);
    let count_builds = || {
        let logs = read_copies(data.path(), "web/built/log.txt").into_iter();
        let counts = logs.map(|log| log.lines().count());
        counts.collect::<Vec<_>>()
    };

    let mut apps = WebApps::new(data.path().to_owned());
    render(&mut apps, root, &settings, allowed).unwrap();
    fs::write(root.join("web/page.txt"), "newer").unwrap();
    render(&mut apps, root, &settings, allowed).unwrap();
    // Also the next time that Offleash opens.
    drop(apps);
    let mut apps = WebApps::new(data.path().to_owned());
    render(&mut apps, root, &settings, allowed).unwrap();
    assert_eq!(count_builds(), [1, 1]);

    fs::write(root.join("web/library.txt"), "23").unwrap();
    render(&mut apps, root, &settings, allowed).unwrap();
    let mut builds = count_builds();
    builds.sort_unstable();
    assert_eq!(builds, [1, 2]);
}

#[test]
fn a_build_that_failed_is_done_again_with_the_code_from_before() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let library = root.join("web/library.txt");
    fs::write(&library, "good").unwrap();
    let changed = fs::metadata(&library).unwrap().modified().unwrap();
    let mut app = app_in(root);
    let build = "alias.build=!mkdir -p built && echo built >> built/log.txt && ! grep -q broken library.txt";
    app["build"] = json!(["git", "-c", build, "build"]);
    app["buildWhenChanged"] = json!(["library.txt"]);
    app["builtFolders"] = json!(["built"]);
    let settings = settings_with(&app).rendering;
    let app = &settings.web.apps[0];
    let mut apps = WebApps::new(data.path().to_owned());
    let mut test = || {
        let working = Working::default();
        let _turn = ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner);
        apps.test(
            root,
            app,
            &settings.web,
            settings.limits(),
            ALLOWED,
            &working,
        )
    };

    test().unwrap();
    fs::write(&library, "broken").unwrap();
    assert!(matches!(test(), Err(RunningError::Failed(..))));
    fs::write(&library, "good").unwrap();
    let file = fs::File::options().write(true).open(&library).unwrap();
    file.set_modified(changed).unwrap();
    test().unwrap();

    // A test has no version before.
    let app = fs::read_dir(data.path().join("web")).unwrap().next();
    let log = app.unwrap().unwrap().path().join("now/web/built/log.txt");
    assert_eq!(fs::read_to_string(log).unwrap().lines().count(), 3);
}

#[test]
fn a_setup_is_tested_up_to_the_step_that_fails() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let mut apps = WebApps::new(data.path().to_owned());
    let mut test = |app: &Value| {
        let settings = settings_with(app).rendering;
        let app = &settings.web.apps[0];
        let working = Working::default();
        let _turn = ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner);
        let tested = apps.test(
            root,
            app,
            &settings.web,
            settings.limits(),
            ALLOWED,
            &working,
        );
        let step = working.step(Side::New).unwrap();
        let said = apps.read_log(app, Side::New, 20);
        assert_eq!(look_at(app, &working, 20).now.unwrap().said, said);
        (tested, step.step, step.has_failed, said)
    };

    let (tested, step, has_failed, _) = test(&app_in(root));
    assert!(matches!(tested, Ok(TestAnswer::Works(None))));
    assert_eq!((step, has_failed), (Step::TakingPictures, false));

    let mut broken = app_in(root);
    let install = "alias.install=!echo the token is $TOKEN && exit 1";
    broken["install"] = json!(["git", "-c", install, "install"]);
    broken["environment"]["TOKEN"] = json!("secret-token");
    let (tested, step, has_failed, said) = test(&broken);
    assert!(matches!(tested, Err(RunningError::Failed(..))));
    assert_eq!((step, has_failed), (Step::Installing, true));
    // An agent can read it, but not the secrets of the user.
    assert!(said.contains("the token is …"), "{said}");
    assert!(!said.contains("secret-token"), "{said}");
    // Also not when the program ends with one.
    let install = "alias.install=!echo error: wrong token $TOKEN && exit 1";
    broken["install"] = json!(["git", "-c", install, "install"]);
    let (tested, ..) = test(&broken);
    let Err(RunningError::Failed(_, reason)) = tested else {
        panic!("it can't be installed");
    };
    assert_eq!(reason, "error: wrong token …");

    let mut elsewhere = app_in(root);
    elsewhere["folder"] = json!("app");
    let (tested, ..) = test(&elsewhere);
    assert!(matches!(tested, Err(RunningError::NoFolder(folder)) if folder == "app"));
}

#[test]
fn a_test_runs_nothing_before_the_user_says_yes() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let settings = settings_with(&app_in(root)).rendering;
    let app = &settings.web.apps[0];
    let mut apps = WebApps::new(data.path().to_owned());
    let mut test = |allowed| {
        let working = Working::default();
        let limits = settings.limits();
        apps.test(root, app, &settings.web, limits, allowed, &working)
    };

    let answer = test(None);
    let is_asked = |trust| matches!(answer, Ok(TestAnswer::NeedsTrust(asked)) if asked == trust);
    assert!(is_asked(Trust::NotGiven));

    let author = [
        "-c",
        "user.name=Other",
        "-c",
        "user.email=other@example.com",
    ];
    let make = ["commit", "--quiet", "--allow-empty", "-m", "theirs"];
    run_git(root, &[&author[..], &make[..]].concat());
    let answer = test(ALLOWED);
    let is_asked = |trust| matches!(answer, Ok(TestAnswer::NeedsTrust(asked)) if asked == trust);
    assert!(is_asked(Trust::WorkOfOthers));
    assert!(!data.path().join("web").exists());
}

#[test]
fn a_changed_setup_counts_for_an_app_that_runs() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let mut apps = WebApps::new(data.path().to_owned());
    let build = "alias.build=!mkdir -p built && echo $NAME > built/name.txt";
    let mut app = app_in(root);
    app["build"] = json!(["git", "-c", build, "build"]);
    app["builtFolders"] = json!(["built"]);
    app["environment"]["NAME"] = json!("first");
    // It writes its port when it starts, and gets the same one again.
    let port_files = || {
        let app = fs::read_dir(data.path().join("web")).ok()?.next()?;
        let app = app.unwrap().path();
        Some(["before", "now"].map(|side| app.join(side).join("web/node_modules/port.txt")))
    };
    let mut look = |app: &Value| {
        for file in port_files().iter().flatten() {
            fs::write(file, "").unwrap();
        }
        render(&mut apps, root, &settings_with(app), ALLOWED).unwrap();
        let built = read_copies(data.path(), "web/built/name.txt");
        let files = port_files().unwrap();
        let started = files.map(|file| !fs::read_to_string(file).unwrap().is_empty());
        (started, built)
    };
    let (_, built) = look(&app);
    assert_eq!(built, ["first\n", "first\n"]);

    app["environment"]["NAME"] = json!("second");
    let (started, built) = look(&app);
    assert_eq!(built, ["second\n", "second\n"]);
    assert_eq!(started, [true, true]);

    let start = app["start"].as_array_mut().unwrap();
    start.push(json!("--nocapture"));
    assert_eq!(look(&app).0, [true, true]);

    app["pages"] = json!(["/"]);
    assert_eq!(look(&app).0, [false, false]);
}

/// An app that runs somewhere already. It has this page everywhere, except at `/version`.
fn deploy(page: &'static str, commit: String) -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    thread::spawn(move || {
        for visitor in server.incoming() {
            let mut visitor = visitor.unwrap();
            let commit = commit.clone();
            thread::spawn(move || {
                let lines = BufReader::new(visitor.try_clone().unwrap()).lines();
                let mut asked = lines
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty());
                let first = asked.next().unwrap_or_default();
                asked.for_each(drop);
                let is_version = first.starts_with("GET /version ");
                let page = if is_version { &commit } else { page };
                // The browser can be gone already.
                let _ = write!(
                    visitor,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                    page.len()
                );
            });
        }
    });
    address
}

/// Nobody listens there any more.
fn address_without_an_app() -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", server.local_addr().unwrap())
}

fn read_commit(root: &Path, name: &str) -> String {
    let commit = process::Command::new("git")
        .args(["rev-parse", name])
        .current_dir(root)
        .output();
    String::from_utf8(commit.unwrap().stdout)
        .unwrap()
        .trim()
        .to_owned()
}

#[test]
fn nothing_runs_for_versions_that_are_deployed() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let commit = read_commit(root, "main");
    let short = commit[..9].to_owned();
    let app = json!({
        "repository": root, "folder": "web", "install": [], "installWhenChanged": [], "start": [], "environment": {},
        "address": "", "pages": ["/", "/settings"],
        "deployed": {
            "before": deploy("old", format!("{{\"commit\":\"{short}\"}}")),
            "now": address_without_an_app(),
            "commitPage": "/version",
        },
    });
    let mut apps = WebApps::new(data.path().to_owned());

    // Nobody has to say yes to that.
    let answer = render(&mut apps, root, &settings_with(&app), None).unwrap();

    let PagesAnswer::Rendered(pages, deployed) = answer else {
        panic!("nothing of the repository runs");
    };
    let same = DeployedCommit::Known {
        commit,
        newer: 0,
        missing: 0,
    };
    assert_eq!(deployed.before, Some(same));
    assert_eq!(deployed.now, Some(DeployedCommit::Unknown));
    assert_eq!(pages.len(), 2);
    for page in &pages {
        assert!(page.rendered.before.is_some());
        assert_eq!(page.problems.before, None);
        let refused = "net::ERR_CONNECTION_REFUSED".to_owned();
        assert_eq!(page.problems.now, Some(PageProblem::NoAnswer(refused)));
    }
    let app_folder = fs::read_dir(data.path().join("web")).unwrap().next();
    let app_folder = app_folder.unwrap().unwrap().path();
    assert!(!app_folder.join("before").exists());
    assert!(!app_folder.join("now").exists());
}

#[test]
fn the_version_that_is_not_deployed_still_needs_a_yes() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let mut app = app_in(root);
    app["deployed"] = json!({ "before": deploy("deployed", String::new()) });
    let settings = settings_with(&app);
    let mut apps = WebApps::new(data.path().to_owned());

    let answer = render(&mut apps, root, &settings, None).unwrap();
    assert!(matches!(answer, PagesAnswer::NeedsTrust(Trust::NotGiven)));

    let answer = render(&mut apps, root, &settings, ALLOWED).unwrap();
    let PagesAnswer::Rendered(pages, deployed) = answer else {
        panic!("it needs no more trust");
    };
    assert_eq!(deployed.before, Some(DeployedCommit::Unknown));
    assert_eq!(deployed.now, None);
    assert!(pages.iter().all(|page| page.problems == Sides::default()));
    let app_folder = fs::read_dir(data.path().join("web")).unwrap().next();
    let app_folder = app_folder.unwrap().unwrap().path();
    assert!(app_folder.join("now/web/page.txt").exists());
    assert!(!app_folder.join("before").exists());

    // The exact version instead.
    let mut exact = settings.clone();
    let app = exact.rendering.web.apps.remove(0);
    exact.rendering.web.apps.push(app.with_code_of(Side::Old));
    render(&mut apps, root, &exact, ALLOWED).unwrap();
    assert_eq!(read_copies(data.path(), "web/page.txt"), ["new", "old"]);
}

#[test]
fn a_deployed_version_without_an_answer_leaves_the_other_one_open() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let missing = address_without_an_app();
    let mut app = app_in(root);
    app["start"] = json!([]);
    app["deployed"] = json!({ "before": missing, "now": deploy("Cart", "abc1234".to_owned()) });
    let settings = settings_with(&app);
    let mut apps = WebApps::new(data.path().to_owned());
    let page = AskedPage {
        page: "/cart".to_owned(),
        sharpness: 1.,
    };
    let (before, events) = mpsc::channel();
    let listeners: Sides<Listener> = Sides {
        before: Box::new(move |event| before.send(event).unwrap_or_default()),
        now: Box::new(|_| ()),
    };
    let _turn = ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner);

    let review = app_in_review(UsedBy::Review(1), root, &settings, None);
    let Ok(LiveAnswer::Opened(sides)) = apps.open_live(review, &page, listeners) else {
        panic!("nothing of the repository runs");
    };

    let mut addresses = Vec::new();
    for event in events.iter() {
        match event {
            LiveEvent::Address(address) => addresses.push(address),
            LiveEvent::NoAnswer => break,
            _ => {}
        }
    }
    assert_eq!(addresses.last(), Some(&format!("{missing}/cart")));
    let why = sides.before.unwrap().why_no_answer();
    assert_eq!(why.as_deref(), Some("ERR_CONNECTION_REFUSED"));
    let now = sides.now.unwrap();
    assert_eq!(read(&now), "Cart");
    let version = settings.rendering.web.apps[0].address_of(Side::New, "/version");
    assert_eq!(now.reader().read(&version).as_deref(), Some("abc1234"));
}

#[test]
fn a_deployed_commit_is_counted_from_the_one_expected_there() {
    let worktree = worktree_with_an_app();
    let root = worktree.path();
    let start = read_commit(root, "main");
    commit(root);
    let own = read_commit(root, "HEAD");
    run_git(root, &["switch", "--quiet", "main"]);
    for name in ["one.txt", "two.txt"] {
        fs::write(root.join(name), "of others").unwrap();
        commit(root);
    }
    let merged = read_commit(root, "HEAD");
    run_git(root, &["switch", "--quiet", "work"]);
    let find = |side, said: &str| {
        let code = Compared {
            root,
            version: &Version::Worktree,
            base: "main",
        };
        find_deployed_commit(code, side, said).unwrap()
    };
    let known = |commit: &str, newer, missing| DeployedCommit::Known {
        commit: commit.to_owned(),
        newer,
        missing,
    };

    assert_eq!(find(Side::Old, &start), known(&start, 0, 0));
    assert_eq!(find(Side::Old, &merged), known(&merged, 2, 0));
    assert_eq!(find(Side::New, &own), known(&own, 0, 0));
    assert_eq!(find(Side::New, &start), known(&start, 0, 1));
    assert_eq!(find(Side::New, &merged), known(&merged, 2, 1));

    let elsewhere = "0123456789abcdef0123456789abcdef01234567";
    let not_here = DeployedCommit::NotHere(elsewhere.to_owned());
    assert_eq!(find(Side::Old, elsewhere), not_here);
    assert_eq!(find(Side::Old, "version 1234567"), DeployedCommit::Unknown);
}

#[test]
fn a_repository_can_be_written_in_another_way() {
    let worktree = worktree_with_an_app();
    let root = worktree.path();
    let mut app = app_in(root);
    app["repository"] = json!(root.join("web").join(".."));
    let settings = settings_with(&app);
    let found = find_web_apps(root, &settings.rendering.web).unwrap();
    let mut wanted = settings_with(&app_in(root)).rendering.web.apps.remove(0);

    assert_eq!(find_same_app(&wanted, &found), Some(&found[0]));
    wanted.folder = "admin".to_owned();
    assert_eq!(find_same_app(&wanted, &found), None);
}

#[test]
fn the_user_can_stop_an_app_that_takes_long() {
    let worktree = worktree_with_an_app();
    let (root, data) = (worktree.path(), TempDir::new().unwrap());
    let mut app = app_in(root);
    app["install"] = json!(["git", "-c", "alias.install=!sleep 60", "install"]);
    let settings = settings_with(&app);
    let working = Working::default();
    let review = AppInReview {
        working: &working,
        ..app_in_review(UsedBy::Review(1), root, &settings, Some(Trust::NotGiven))
    };
    let mut apps = WebApps::new(data.path().to_owned());

    let started = Instant::now();
    let stopped = thread::scope(|scope| {
        scope.spawn(|| {
            let is_installing = || {
                working
                    .step(Side::New)
                    .is_some_and(|doing| doing.step == Step::Installing)
            };
            wait_until(is_installing);
            working.cancel();
        });
        apps.render(review)
    });

    assert!(matches!(stopped, Err(RunningError::Cancelled)));
    assert!(started.elapsed() < Duration::from_secs(30));
}

fn wait_until(mut is_so: impl FnMut() -> bool) {
    let started = Instant::now();
    while !is_so() {
        assert!(started.elapsed() < LONGEST_STOP, "a server goes on");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Of both versions.
fn servers_in(data_folder: &Path) -> Vec<String> {
    let ports = read_copies(data_folder, "web/node_modules/port.txt").into_iter();
    ports.map(|port| format!("127.0.0.1:{port}")).collect()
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
        "start": [env::current_exe().unwrap(), "serve", "--exact", "--ignored"],
        "environment": { PORT: "{port}" },
        "address": "http://localhost:5173",
        "pages": ["/", "/settings"],
    })
}

fn settings_with(app: &Value) -> Settings {
    let data = TempDir::new().unwrap();
    let own = json!({ "rendering": { "web": { "apps": [app] } } });
    fs::write(data.path().join("settings.json"), own.to_string()).unwrap();
    SettingsFile::in_folder(data.path()).read().unwrap()
}

fn render(
    apps: &mut WebApps,
    root: &Path,
    settings: &Settings,
    allowed: Option<Trust>,
) -> Result<PagesAnswer, RunningError> {
    render_for(UsedBy::Review(1), apps, root, settings, allowed)
}

fn render_for(
    used_by: UsedBy,
    apps: &mut WebApps,
    root: &Path,
    settings: &Settings,
    allowed: Option<Trust>,
) -> Result<PagesAnswer, RunningError> {
    // Another test can have failed.
    let _turn = ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner);
    apps.render(app_in_review(used_by, root, settings, allowed))
}

fn app_in_review<'a>(
    used_by: UsedBy,
    root: &'a Path,
    settings: &'a Settings,
    allowed: Option<Trust>,
) -> AppInReview<'a> {
    AppInReview {
        code: Compared {
            root,
            version: &Version::Worktree,
            base: "main",
        },
        app: &settings.rendering.web.apps[0],
        used_by,
        settings: &settings.rendering.web,
        limits: settings.rendering.limits(),
        allowed,
        // They all wait for the answer.
        working: Box::leak(Box::default()),
    }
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
