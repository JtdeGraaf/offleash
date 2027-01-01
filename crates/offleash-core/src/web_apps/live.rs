//! A page of a web app that the user can use. It runs in a browser that nobody sees, and its pictures are shown elsewhere.

use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::running::RunningError;
use crate::running::failed;
use crate::running::progress::Working;
use crate::spot::Spot;
use crate::web_apps::connection::{Connection, Event, Running};
use crate::web_apps::elements::{Pressed, script_for};
use crate::web_apps::happening::{Change, Errors, Happening};
use crate::web_apps::keys::Key;
use crate::web_apps::starting::{Start, Started, no_browser};

pub(super) const LONGEST_SWITCH: Duration = Duration::from_secs(2);
pub(super) const TIME_BETWEEN_TRIES: Duration = Duration::from_millis(50);
const PICTURE_QUALITY: u8 = 85;
/// Until then nobody sees the other version either.
const LONGEST_FIRST_ANSWER: Duration = Duration::from_secs(5);

/// Of the part of a page that is on screen, in pixels of the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

/// What happens when nobody answers at the address of a page that opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WithoutAnswer {
    Fails,
    /// The browser tells about it with `LiveEvent::NoAnswer`, and the user can try again.
    StaysOpen,
}

/// What the user does with a page.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// The number of clicks right after each other, from one.
    Press(Spot, usize),
    Release(Spot, usize),
    /// Whether the button is down.
    Move(Spot, bool),
    /// How far, to the right and down.
    Scroll(Spot, f32, f32),
    Text(String),
    Key(Key),
}

pub enum LiveEvent {
    /// How the page looks now, as a JPEG.
    Picture(Vec<u8>),
    /// Where the page is now, such as `http://localhost:5173/cart`.
    Address(String),
    /// Nobody answers there. The address comes first.
    NoAnswer,
    /// Whether the user has to wait for the page.
    Loading(bool),
    /// An error that the page did not handle.
    Failed(String),
    /// The page waits for an answer.
    Question(Question),
    Answered,
    /// The browser stopped.
    Ended,
}

/// Such as "Are you sure?". The browser shows it outside of the page, so nobody sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub text: String,
    /// Otherwise it only tells something.
    pub can_say_no: bool,
}

pub type Listener = Box<dyn FnMut(LiveEvent) + Send>;

pub struct LivePage {
    browser: Connection,
    /// How the browser calls the page.
    session: String,
    running: Running,
    happening: Happening,
    /// Null unless the button is down here because of the other version.
    pub(super) pressed: Mutex<Option<Box<Pressed>>>,
    /// The last click in the other version was not done here, so what the user types is not for this one.
    pub(super) is_lost: AtomicBool,
}

/// Answers the questions of a page. It stands apart, because until then the page does nothing else that it is asked.
pub struct Answerer {
    browser: Connection,
    session: String,
}

/// Reads something else of the app. It stands apart, because the user doesn't have to wait for it.
#[derive(Clone)]
pub struct Reader {
    browser: Connection,
    session: String,
}

impl Reader {
    /// As the user who is signed in. Null when the app of the open page has nothing to read there.
    pub fn read(&self, address: &str) -> Option<String> {
        let script = script_for("readFrom", &[json!(address)]);
        let asked = json!({ "expression": script, "awaitPromise": true, "returnByValue": true });
        let session = Some(self.session.as_str());
        let answer = self.browser.ask(session, "Runtime.evaluate", asked).ok()?;
        answer["result"]["value"].as_str().map(ToOwned::to_owned)
    }
}

/// `answer` is what the browser says after it went to a page.
fn is_there(answer: &Value) -> Result<(), String> {
    match answer["errorText"].as_str() {
        Some(reason) => Err(reason.to_owned()),
        None => Ok(()),
    }
}

impl LivePage {
    /// `listen` is called on another thread, and the next picture waits for it.
    pub fn open(
        start: Start,
        address: &str,
        size: PageSize,
        listen: Listener,
        without_answer: WithoutAnswer,
    ) -> Result<Self, RunningError> {
        let working = start.working.clone();
        let longest = match without_answer {
            WithoutAnswer::Fails => start.longest_answer,
            WithoutAnswer::StaysOpen => LONGEST_FIRST_ANSWER,
        };
        let happening = Happening::default();
        let Started {
            name,
            log,
            browser,
            session,
            running,
        } = start.open(follow(listen, happening.clone()))?;
        let page = Self {
            browser,
            session,
            running,
            happening,
            pressed: Mutex::default(),
            is_lost: AtomicBool::default(),
        };
        let shown = page.prepare(size);
        let shown = shown.and_then(|()| page.show_first(address, longest, &working));
        let Err(reason) = shown else {
            return Ok(page);
        };
        working.check()?;
        if page.browser.is_silent() {
            return Err(no_browser(&name, &reason, &log));
        }
        match without_answer {
            WithoutAnswer::Fails => Err(failed(&name, &reason)),
            WithoutAnswer::StaysOpen => Ok(page),
        }
    }

    fn prepare(&self, size: PageSize) -> Result<(), String> {
        // Without it the page thinks that the user is somewhere else.
        self.ask(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
        )?;
        self.ask("Page.enable", json!({}))?;
        self.ask("Runtime.enable", json!({}))?;
        // Only to know when it is busy, so the browser doesn't have to keep the answers.
        self.ask("Network.enable", json!({ "maxTotalBufferSize": 0 }))?;
        self.resize(size)
    }

    fn show_first(
        &self,
        address: &str,
        longest: Duration,
        working: &Working,
    ) -> Result<(), String> {
        let (session, to) = (&self.session, json!({ "url": address }));
        let browser = &self.browser;
        is_there(&browser.ask_while_wanted(session, "Page.navigate", to, longest, working)?)
    }

    /// The page moves its content to fit, as in a window of this size.
    pub fn resize(&self, size: PageSize) -> Result<(), String> {
        let (width, height) = (size.width.round(), size.height.round());
        // Zero leaves the sharpness as it was when the browser started.
        let metrics = json!({ "width": width as u32, "height": height as u32, "deviceScaleFactor": 0, "mobile": false });
        self.ask("Emulation.setDeviceMetricsOverride", metrics)?;
        // Without a new start, a page that is loading can keep its last picture.
        self.ask("Page.stopScreencast", json!({}))?;
        let pictures = json!({ "format": "jpeg", "quality": PICTURE_QUALITY });
        self.ask("Page.startScreencast", pictures)?;
        Ok(())
    }

    /// Stops the page when this is gone.
    pub(super) fn running(&self) -> Running {
        self.running.clone()
    }

    pub fn go_to(&self, address: &str) -> Result<(), String> {
        is_there(&self.ask("Page.navigate", json!({ "url": address }))?)
    }

    /// Stays where it is on the first page.
    pub fn go_back(&self) -> Result<(), String> {
        if let Some(earlier) = self.find_earlier()? {
            self.ask("Page.navigateToHistoryEntry", json!({ "entryId": earlier }))?;
        }
        Ok(())
    }

    pub fn can_go_back(&self) -> bool {
        // It can be closed by now.
        self.find_earlier().is_ok_and(|earlier| earlier.is_some())
    }

    pub fn reload(&self) -> Result<(), String> {
        self.ask("Page.reload", json!({}))?;
        Ok(())
    }

    /// How the browser calls the page before this one.
    fn find_earlier(&self) -> Result<Option<Value>, String> {
        let started = Instant::now();
        let history = loop {
            match self.ask("Page.getNavigationHistory", json!({})) {
                // For a moment there is no page, while it goes to another one.
                Err(_) if started.elapsed() < LONGEST_SWITCH => thread::sleep(TIME_BETWEEN_TRIES),
                answer => break answer?,
            }
        };
        let current = history["currentIndex"].as_u64().unwrap_or_default() as usize;
        // The browser starts with an empty page.
        let earlier = current.checked_sub(1).filter(|earlier| *earlier > 0);
        Ok(earlier.map(|earlier| history["entries"][earlier]["id"].clone()))
    }

    pub fn send(&self, input: &Input) {
        match input {
            Input::Press(spot, clicks) => self.use_mouse("mousePressed", *spot, true, *clicks),
            Input::Release(spot, clicks) => self.use_mouse("mouseReleased", *spot, false, *clicks),
            Input::Move(spot, is_down) => self.use_mouse("mouseMoved", *spot, *is_down, 0),
            Input::Scroll(spot, right, down) => {
                let scroll = json!({ "type": "mouseWheel", "x": spot.x, "y": spot.y, "deltaX": right, "deltaY": down });
                self.tell("Input.dispatchMouseEvent", scroll);
            }
            Input::Text(text) => self.write(text),
            Input::Key(key) => self.press_key(key),
        }
    }

    fn use_mouse(&self, what: &str, spot: Spot, is_down: bool, clicks: usize) {
        let button = if is_down || clicks > 0 {
            "left"
        } else {
            "none"
        };
        let event = json!({
            "type": what, "x": spot.x, "y": spot.y, "button": button, "buttons": u8::from(is_down), "clickCount": clicks,
        });
        self.tell("Input.dispatchMouseEvent", event);
    }

    /// Key by key, as people type. Some fields only understand that.
    pub(super) fn type_letters(&self, text: &str) {
        for letter in text.chars() {
            match letter {
                '\r' => {}
                '\n' => self.press_key(&Key::new("enter")),
                '\t' => self.press_key(&Key::new("tab")),
                letter => self.write(letter.encode_utf8(&mut [0; 4])),
            }
        }
    }

    /// In one go.
    pub(super) fn insert(&self, text: &str) {
        self.tell("Input.insertText", json!({ "text": text }));
    }

    /// A single letter is a key, because some pages listen to keys.
    fn write(&self, text: &str) {
        let mut letters = text.chars();
        let (Some(letter), None) = (letters.next(), letters.next()) else {
            return self.insert(text);
        };
        let (place, code) = key_of(letter);
        let mut event = json!({
            "type": "keyDown", "key": text, "text": text, "code": place, "windowsVirtualKeyCode": code,
        });
        self.tell("Input.dispatchKeyEvent", event.clone());
        event["type"] = "keyUp".into();
        event["text"] = "".into();
        self.tell("Input.dispatchKeyEvent", event);
    }

    fn press_key(&self, key: &Key) {
        let Some((name, code)) = key.in_browser() else {
            return;
        };
        let modifiers = u8::from(key.alt) + 2 * u8::from(key.ctrl) + 8 * u8::from(key.shift);
        let mut event = json!({ "type": "keyDown", "key": name, "code": name, "windowsVirtualKeyCode": code, "modifiers": modifiers });
        if name == "Enter" {
            event["text"] = "\r".into();
        }
        self.tell("Input.dispatchKeyEvent", event.clone());
        event["type"] = "keyUp".into();
        event["text"] = "".into();
        self.tell("Input.dispatchKeyEvent", event);
    }

    /// What the browser says when nobody answers, such as `ERR_CONNECTION_REFUSED`. Null when it doesn't tell.
    pub fn why_no_answer(&self) -> Option<String> {
        let started = Instant::now();
        loop {
            // The page that tells it needs a moment too.
            match self.call("whyNoAnswer", &[]) {
                None if started.elapsed() < LONGEST_SWITCH => thread::sleep(TIME_BETWEEN_TRIES),
                reason => return reason,
            }
        }
    }

    pub fn reader(&self) -> Reader {
        Reader {
            browser: self.browser.clone(),
            session: self.session.clone(),
        }
    }

    pub fn answerer(&self) -> Answerer {
        Answerer {
            browser: self.browser.clone(),
            session: self.session.clone(),
        }
    }

    pub(super) fn browser(&self) -> &Connection {
        &self.browser
    }

    pub(super) fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        self.browser.ask(Some(&self.session), method, params)
    }

    /// Null when the page doesn't answer. It never does while it asks the user something.
    pub(super) fn ask_unless_asked(&self, method: &str, params: Value) -> Option<Value> {
        if self.asks_user() {
            return None;
        }
        let asks_user = || self.asks_user();
        let answer = self
            .browser
            .ask_unless(&self.session, method, params, asks_user);
        answer.ok()
    }

    pub(super) fn asks_user(&self) -> bool {
        self.happening.asks_user()
    }

    pub(super) fn is_fetching(&self) -> bool {
        self.happening.is_fetching()
    }

    pub(super) fn has_ended(&self) -> bool {
        self.happening.has_ended()
    }

    fn tell(&self, method: &str, params: Value) {
        self.browser.tell(&self.session, method, params);
    }
}

impl Answerer {
    /// Something to fill in keeps the text that the page suggests.
    pub fn answer(&self, is_yes: bool) {
        let answer = json!({ "accept": is_yes });
        self.browser
            .tell(&self.session, "Page.handleJavaScriptDialog", answer);
    }
}

/// Where a letter is on a keyboard, and its number. Only letters and digits have a place that is always the same.
fn key_of(letter: char) -> (String, u32) {
    let code = letter.to_ascii_uppercase();
    let place = match code {
        'A'..='Z' => format!("Key{code}"),
        '0'..='9' => format!("Digit{code}"),
        ' ' => "Space".to_owned(),
        _ => return (String::new(), 0),
    };
    (place, code.into())
}

fn follow(listen: Listener, happening: Happening) -> impl FnMut(&Connection, Option<Event>) + Send {
    let mut tell = tell_events(listen);
    move |browser, event| {
        let change = Change::of(event.as_ref());
        tell(browser, event);
        // After who listens heard it, so nobody knows more than they do.
        if let Some(change) = change {
            happening.take_over(change);
        }
    }
}

fn tell_events(mut listen: Listener) -> impl FnMut(&Connection, Option<Event>) + Send {
    let mut errors = Errors::default();
    let mut own_page = None;
    let mut own_context = Value::Null;
    move |browser, event| {
        let Some(event) = event else {
            return listen(LiveEvent::Ended);
        };
        if let Some(error) = errors.take_over(&event) {
            listen(LiveEvent::Failed(error));
        }
        let Event {
            session,
            method,
            params,
        } = event;
        match method.as_str() {
            "Page.screencastFrame" => {
                let picture = params["data"].as_str().unwrap_or_default();
                if let Ok(picture) = STANDARD.decode(picture) {
                    listen(LiveEvent::Picture(picture));
                }
                // Only now the browser sends the next one, so they never pile up.
                let shown = json!({ "sessionId": params["sessionId"] });
                browser.tell(&session, "Page.screencastFrameAck", shown);
            }
            "Page.frameNavigated" if params["frame"]["parentId"].is_null() => {
                // The browser shows a page of its own when nobody answers.
                let missed = params["frame"]["unreachableUrl"].as_str();
                if let Some(address) = missed.or(params["frame"]["url"].as_str()) {
                    listen(LiveEvent::Address(address.to_owned()));
                }
                if missed.is_some() {
                    listen(LiveEvent::NoAnswer);
                }
            }
            // Another page inside of the page can load for as long as it wants.
            "Page.frameStartedLoading" | "Page.frameStoppedLoading"
                if own_page.as_ref() == Some(&params["frameId"]) =>
            {
                listen(LiveEvent::Loading(method == "Page.frameStartedLoading"));
            }
            "Page.navigatedWithinDocument" if own_page.as_ref() == Some(&params["frameId"]) => {
                if let Some(address) = params["url"].as_str() {
                    listen(LiveEvent::Address(address.to_owned()));
                }
            }
            "Page.javascriptDialogOpening" if params["type"] == "beforeunload" => {
                let leave = json!({ "accept": true });
                browser.tell(&session, "Page.handleJavaScriptDialog", leave);
            }
            "Page.javascriptDialogOpening" => listen(LiveEvent::Question(Question {
                text: params["message"].as_str().unwrap_or_default().to_owned(),
                can_say_no: params["type"] != "alert",
            })),
            "Page.javascriptDialogClosed" => listen(LiveEvent::Answered),
            // There is only one page to see, so a new tab opens in the same place.
            "Page.windowOpen" => {
                browser.tell(&session, "Page.navigate", json!({ "url": params["url"] }));
            }
            "Target.targetCreated" if params["targetInfo"]["type"] == "page" => {
                let page = &params["targetInfo"]["targetId"];
                let context = &params["targetInfo"]["browserContextId"];
                if own_page.is_none() {
                    own_context = context.clone();
                }
                // One in another context is ours, to draw something.
                let is_of_page = own_context == *context;
                if own_page.get_or_insert_with(|| page.clone()) != page && is_of_page {
                    browser.tell("", "Target.closeTarget", json!({ "targetId": page }));
                }
            }
            _ => {}
        }
    }
}

/// These need a browser that is on this PC, as the pull request checks have.
#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;
    use std::rc::Rc;
    use std::sync::mpsc::{self, Receiver};
    use std::sync::{MutexGuard, PoisonError};

    use tempfile::TempDir;

    use super::*;
    use crate::program::hidden_command;
    use crate::running::programs::find_first;
    use crate::settings::SettingsFile;
    use crate::web_apps::elements::{Gesture, Target};
    use crate::web_apps::shots::{
        Comparison, ComparisonKind, ComparisonTexts, Sharpness, Shot, ShotPart,
    };

    const SHARP: Sharpness = Sharpness {
        wanted: 2.,
        longest_side: 12_000.,
    };

    const PAGE: &str = "<title>none</title><style>body { margin: 0 } button, input { position: absolute; left: 0; width: 200px; height: 50px }</style>\
        <button onclick='document.title += \" clicked\"'>Click</button>\
        <input style='top: 100px' oninput='document.title = value' onkeydown='if (key(event)) document.title += \" \" + key(event)'>\
        <a style='position: absolute; top: 200px' href='/second'>Second page</a><p style='height: 5000px'>\
        <a style='position: absolute; top: 300px' href='/tab' target='_blank'>New tab</a>\
        <select style='position: absolute; top: 400px' onchange='document.title = value'><option>Small<option disabled>Large<option>Huge</select>\
        <button style='top: 500px' name='ask' onclick='document.title = confirm(\"Sure?\")'>Ask</button>\
        <script>const key = (event) => event.key.length > 1 || event.ctrlKey ? event.key : ''</script>";

    struct Opened {
        page: LivePage,
        events: Receiver<LiveEvent>,
        _profile: TempDir,
        /// The last to go, so the next test starts its browser when this one is gone.
        _turn: Turn,
    }

    /// A small PC is too busy to answer in time when every test has a browser at once.
    static ONE_TEST: Mutex<()> = Mutex::new(());

    /// A test can have more than one browser.
    const LONGEST_START: Duration = Duration::from_secs(15);
    type Turn = Rc<MutexGuard<'static, ()>>;

    fn wait_for_turn() -> Turn {
        let turn = ONE_TEST.lock();
        // Another test can have failed.
        Rc::new(turn.unwrap_or_else(PoisonError::into_inner))
    }

    fn size(width: f32, height: f32) -> PageSize {
        PageSize { width, height }
    }

    /// Of a JPEG.
    fn size_of(picture: &[u8]) -> (u16, u16) {
        let mut place = 2;
        loop {
            let number = |from: usize| u16::from_be_bytes([picture[from], picture[from + 1]]);
            if (0xffc0..=0xffc2).contains(&number(place)) {
                return (number(place + 7), number(place + 5));
            }
            place += 2 + usize::from(number(place + 2));
        }
    }

    impl Opened {
        fn new() -> Self {
            Self::open(wait_for_turn())
        }

        fn two() -> (Self, Self) {
            let turn = wait_for_turn();
            (Self::open(turn.clone()), Self::open(turn))
        }

        fn open(turn: Turn) -> Self {
            let server = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}/", server.local_addr().unwrap());
            thread::spawn(move || {
                for visitor in server.incoming() {
                    let mut visitor = visitor.unwrap();
                    let lines = BufReader::new(visitor.try_clone().unwrap()).lines();
                    lines.map_while(Result::ok).find(|line| line.is_empty());
                    let head =
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n";
                    // The browser can be gone already.
                    let _ = write!(
                        visitor,
                        "{head}Content-Length: {}\r\n\r\n{PAGE}",
                        PAGE.len()
                    );
                }
            });
            let profile = TempDir::new().unwrap();
            let settings = SettingsFile::in_folder(profile.path()).read().unwrap();
            let browser = find_first(&settings.rendering.web.browsers).unwrap();
            let mut command = hidden_command(browser);
            let folder = format!(
                "--user-data-dir={}",
                profile.path().join("browser").display()
            );
            command.args([
                "--headless=new",
                "--force-device-scale-factor=1.5",
                "--disable-gpu",
                "--no-first-run",
                &folder,
                "about:blank",
            ]);
            let (sender, events) = mpsc::channel();
            // The test can be over.
            let listen = Box::new(move |event| sender.send(event).unwrap_or_default());
            let start = Start {
                name: "browser".to_owned(),
                command,
                log: profile.path().join("browser.log"),
                longest_start: LONGEST_START,
                longest_answer: LONGEST_START,
                working: Working::default(),
            };
            let page = LivePage::open(
                start,
                &address,
                size(800., 600.),
                listen,
                WithoutAnswer::Fails,
            )
            .unwrap();
            let opened = Self {
                page,
                events,
                _profile: profile,
                _turn: turn,
            };
            opened.wait_for("document.readyState", "complete");
            opened
        }

        fn find(&self, script: &str) -> Value {
            let asked = json!({ "expression": script, "returnByValue": true });
            let answer = self.page.ask("Runtime.evaluate", asked);
            // There is no page while it goes to another one.
            answer.map_or(Value::Null, |mut answer| answer["result"]["value"].take())
        }

        #[track_caller]
        fn wait_for(&self, script: &str, expected: impl Into<Value>) {
            let (started, expected) = (Instant::now(), expected.into());
            while self.find(script) != expected {
                let found = self.find(script);
                assert!(started.elapsed() < LONGEST_START, "{script} is {found}");
                thread::sleep(TIME_BETWEEN_TRIES);
            }
        }

        /// As when the user clicked on it in the other version.
        fn click_same(&self, target: &Target) -> bool {
            let pressed = self.page.follow(Gesture::Press(1), Some(target));
            let released = self.page.follow(Gesture::Release(1), Some(target));
            assert_eq!(pressed.is_some(), released.is_some());
            pressed.is_some()
        }

        /// What this script gives, in the middle.
        fn spot_of(&self, element: &str) -> Spot {
            let script = format!(
                "box = ({element}).getBoundingClientRect(); [box.left + box.width / 2, box.top + box.height / 2]"
            );
            let [x, y] = serde_json::from_value(self.find(&script)).unwrap();
            Spot { x, y }
        }

        /// Does it here, and the same in the other.
        fn do_in_both(&self, other: &Self, gesture: Gesture, spot: Spot) -> Option<Spot> {
            let target = self.page.point_at(spot);
            self.page.send(&match gesture {
                Gesture::Move(is_down) => Input::Move(spot, is_down),
                Gesture::Press(clicks) => Input::Press(spot, clicks),
                Gesture::Release(clicks) => Input::Release(spot, clicks),
                Gesture::Scroll(right, down) => Input::Scroll(spot, right, down),
            });
            other.page.follow(gesture, target.as_ref())
        }

        fn click_in_both(&self, other: &Self, element: &str) {
            let spot = self.spot_of(element);
            for gesture in [Gesture::Move(false), Gesture::Press(1), Gesture::Release(1)] {
                let done = self.do_in_both(other, gesture, spot);
                assert!(done.is_some(), "{gesture:?} on {element}");
            }
        }

        fn click(&self, y: f32) {
            let spot = Spot { x: 20., y };
            self.page.send(&Input::Press(spot, 1));
            self.page.send(&Input::Release(spot, 1));
        }
    }

    #[test]
    fn a_page_does_what_the_user_does() {
        let opened = Opened::new();
        let key = |name: &str, ctrl| {
            let name = name.to_owned();
            Input::Key(Key {
                name,
                ctrl,
                shift: false,
                alt: false,
            })
        };

        opened.click(20.);
        opened.wait_for("document.title", "none clicked");

        opened.click(120.);
        for letter in ["é", "a", "€", " and more"] {
            opened.page.send(&Input::Text(letter.to_owned()));
        }
        opened.wait_for("document.title", "éa€ and more");
        opened.page.send(&key("backspace", false));
        opened.wait_for("document.title", "éa€ and mor");
        opened.page.send(&key("a", true));
        opened.page.send(&Input::Text("x".to_owned()));
        opened.wait_for("document.title", "x");

        opened
            .page
            .send(&Input::Scroll(Spot { x: 400., y: 400. }, 0., 300.));
        opened.wait_for("scrollY", 300);
    }

    #[test]
    fn a_page_gets_another_size_with_sharp_pictures() {
        let opened = Opened::new();

        opened.page.resize(size(390., 700.)).unwrap();

        opened.wait_for("[innerWidth, innerHeight].join()", "390,700");
        let mut sizes = Vec::new();
        while sizes.last() != Some(&(390 * 3 / 2, 700 * 3 / 2)) {
            match opened.events.recv_timeout(LONGEST_START) {
                Ok(LiveEvent::Picture(picture)) => sizes.push(size_of(&picture)),
                Ok(_) => {}
                Err(_) => panic!("the pictures were {sizes:?}"),
            }
        }
    }

    #[test]
    fn what_the_user_clicks_on_can_be_read_without_what_was_typed() {
        let opened = Opened::new();
        opened.find("document.querySelector('input').value = 'secret'");

        let at = |y| opened.page.describe(Spot { x: 20., y });

        assert_eq!(at(20.), "<button>Click");
        assert_eq!(at(120.), "<input>");
        assert_eq!(at(210.), "<a href=\"/second\">Second page");

        // What only catches clicks is not what the user means.
        opened.find("document.body.insertAdjacentHTML('beforeend', '<div style=\"position: fixed; inset: 0\"></div>')");
        assert_eq!(at(20.), "<button>Click");
        let place = opened.page.pick_at(Spot { x: 20., y: 120. }).unwrap().place;
        assert_eq!((place.y, place.width, place.height), (100., 200., 50.));
    }

    #[test]
    fn a_page_can_go_back_right_after_it_went_somewhere() {
        let opened = Opened::new();
        let first = opened.find("location.href");

        for name in ["second", "third"] {
            let address = format!("{}{name}", first.as_str().unwrap());
            opened.page.go_to(&address).unwrap();
            assert!(opened.page.can_go_back());
        }
    }

    #[test]
    fn a_page_forgets_what_the_user_did_when_it_loads_again() {
        let opened = Opened::new();
        opened.find("document.title = 'changed'");

        opened.page.reload().unwrap();

        opened.wait_for("document.title", "none");
    }

    #[test]
    fn a_page_tells_that_it_loads_and_what_went_wrong() {
        let opened = Opened::new();
        opened.page.reload().unwrap();
        opened.find("setTimeout(() => { throw new Error('No price') })");

        let mut loading = Vec::new();
        let error = loop {
            match opened.events.recv_timeout(LONGEST_START).unwrap() {
                LiveEvent::Loading(is_loading) => loading.push(is_loading),
                LiveEvent::Failed(error) => break error,
                _ => {}
            }
        };
        assert_eq!(error, "Error: No price");
        assert!(loading.contains(&true), "{loading:?}");
    }

    #[test]
    fn what_a_browser_shows_outside_of_the_page_is_told() {
        let opened = Opened::new();

        let spot = Spot { x: 20., y: 410. };
        let pointed = opened.page.press(spot, 1).unwrap();
        let choices = pointed.choices.unwrap();
        let options = choices.options.iter();
        let options: Vec<_> = options
            .map(|one| (one.text.as_str(), one.can_be_chosen))
            .collect();
        assert_eq!(options, [("Small", true), ("Large", false), ("Huge", true)]);
        assert_eq!(choices.chosen, 0);
        assert!(opened.page.choose(&pointed.target, "Huge"));
        assert!(!opened.page.choose(&pointed.target, "Large"));
        opened.wait_for("document.title", "Huge");

        opened.click(520.);
        let mut events = opened.events.iter();
        let question = events.find_map(|event| match event {
            LiveEvent::Question(question) => Some((question.text, question.can_say_no)),
            _ => None,
        });
        assert_eq!(question, Some(("Sure?".to_owned(), true)));
        opened.page.answerer().answer(true);
        opened.wait_for("document.title", "true");

        opened.click(305.);
        opened.wait_for("location.pathname", "/tab");
        let targets = || {
            opened
                .page
                .browser
                .ask(None, "Target.getTargets", json!({}))
                .unwrap()
        };
        let count = || {
            targets()["targetInfos"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|one| one["type"] == "page")
                .count()
        };
        let started = Instant::now();
        while count() > 1 {
            assert!(started.elapsed() < LONGEST_START, "the tab stays open");
        }
    }

    #[test]
    fn the_same_thing_is_found_in_another_version() {
        let (old, new) = Opened::two();
        // As if a new version has more above it, and another text.
        new.find("ask = document.querySelector('[name=ask]'); ask.style.top = '900px'; ask.innerText = 'Really?'; ask.onclick = null; onclick = (event) => document.title = event.target.name");
        let ask = old.page.press(Spot { x: 20., y: 520. }, 1).unwrap().target;
        let link = old.page.press(Spot { x: 20., y: 205. }, 1).unwrap().target;

        assert!(new.click_same(&ask));
        new.wait_for("document.title", "ask");
        new.find("document.querySelectorAll('a').forEach((link) => link.remove())");
        assert!(!new.click_same(&link));
    }

    #[test]
    fn a_button_is_never_pressed_when_another_one_could_be_meant() {
        let (old, new) = Opened::two();
        let show = |opened: &Opened, buttons: &str| {
            opened.find(&format!(
                "document.body.innerHTML = `{buttons}`; onclick = (event) => document.title = event.target.closest('p').innerText"
            ));
        };
        let row = |top: usize, name: &str, button: &str| {
            format!(
                "<p style='position: absolute; margin: 0; top: {top}px'>{name}<button>{button}</button></p>"
            )
        };
        let press = |y| old.page.press(Spot { x: 20., y }, 1).unwrap().target;

        show(&old, &row(0, "", "Export"));
        show(&new, &row(0, "", "Delete"));
        assert!(!new.click_same(&press(20.)));

        let rows = |names: [&str; 2]| {
            let [first, second] = names;
            row(0, first, "Delete") + &row(100, second, "Delete")
        };
        show(&old, &rows(["Ann", "Bob"]));
        show(&new, &rows(["Bob", "Cas"]));
        assert!(!new.click_same(&press(20.)));
        assert!(new.click_same(&press(120.)));
        new.wait_for("document.title.includes('Bob')", true);
    }

    /// The lists of a library: they open on press, below everything is something that closes them, and all arrows are
    /// called "Open".
    const LISTS: &str = r#"
        <style>.list { position: relative } .options, .behind { position: fixed } .behind { inset: 0 } .options { top: 300px }</style>
        <script>
          const show = (names) => names.map((name) => `<div class=list><div><label>${name}</label><input>
            <button aria-label=Open onmousedown="openList('${name}')">v</button></div></div>`).join('')
          const openList = (name) => {
            document.title = 'open ' + name
            document.body.insertAdjacentHTML('beforeend', `<div id=shown><div class=behind onclick="closeList('nothing')"></div>
              <ul class=options>${['Ten', 'Twenty'].map((one) => `<li role=option onclick="closeList('${name} ${one}')">${one}</li>`).join('')}</ul></div>`)
          }
          const closeList = (chosen) => { shown.remove(); document.title = chosen }
        </script>"#;

    fn show_lists(opened: &Opened, names: &str, before: &str) {
        let page = json!(format!("{LISTS}<main></main>"));
        opened.find(&format!(
            "document.open(); document.write({page}); document.close()"
        ));
        opened.find(&format!(
            "document.querySelector('main').innerHTML = `{before}` + show({names})"
        ));
    }

    #[test]
    fn a_list_of_a_library_works_in_both_versions_also_after_the_layout_changed() {
        let (old, new) = Opened::two();
        show_lists(&old, "['Country', 'Size']", "");
        show_lists(
            &new,
            "['Colour', 'Size', 'Country']",
            "<h1 style='height: 90px'>New</h1>",
        );

        old.click_in_both(&new, "document.querySelectorAll('button')[0]");
        new.wait_for("document.title", "open Country");
        old.click_in_both(&new, "document.querySelectorAll('li')[1]");
        old.wait_for("document.title", "Country Twenty");
        new.wait_for("document.title", "Country Twenty");

        old.click_in_both(&new, "document.querySelectorAll('button')[1]");
        new.wait_for("document.title", "open Size");
        // Beside the list, to close it.
        old.click_in_both(&new, "document.querySelector('.behind')");
        old.wait_for("document.title", "nothing");
        new.wait_for("document.title", "nothing");
    }

    #[test]
    fn an_arrow_of_a_list_that_is_gone_is_not_pressed() {
        let (old, new) = Opened::two();
        show_lists(&old, "['Country', 'Size']", "");
        show_lists(&new, "['Colour', 'Size']", "");
        new.find("document.title = 'as it was'");
        let country = old.spot_of("document.querySelector('button')");

        assert_eq!(old.do_in_both(&new, Gesture::Move(false), country), None);
        assert_eq!(old.do_in_both(&new, Gesture::Press(1), country), None);
        assert_eq!(old.do_in_both(&new, Gesture::Release(1), country), None);

        old.wait_for("document.title", "open Country");
        new.wait_for("document.title", "as it was");
    }

    #[test]
    fn a_menu_opens_under_the_pointer_in_both_versions() {
        let (old, new) = Opened::two();
        let show = |opened: &Opened, top: usize| {
            opened.find(&format!(
                "document.body.innerHTML = `<style>ul {{ display: none }} nav:hover ul {{ display: block }}</style>
                 <nav style='position: absolute; top: {top}px'><a href='#'>File</a><ul><li role=menuitem onclick='document.title = innerText'>Save</li></ul></nav>`"
            ));
        };
        show(&old, 0);
        show(&new, 300);

        let file = old.spot_of("document.querySelector('a')");
        let pointed = old.do_in_both(&new, Gesture::Move(false), file).unwrap();

        assert!((pointed.y - file.y - 300.).abs() < 2., "{pointed:?}");
        new.wait_for(
            "getComputedStyle(document.querySelector('ul')).display",
            "block",
        );
        old.click_in_both(&new, "document.querySelector('li')");
        new.wait_for("document.title", "Save");
    }

    #[test]
    fn dragging_and_scrolling_work_in_both_versions() {
        let (old, new) = Opened::two();
        let show = |opened: &Opened, width: usize, top: usize| {
            opened.find(&format!(
                "document.body.innerHTML = `<div style='height: {top}px'></div><input type=range name=price value=0 style='position: static; width: {width}px'>
                 <div id=knob style='position: absolute; left: 0; top: 200px; width: 20px; height: 20px'></div>
                 <div id=part style='position: absolute; top: 300px; width: 300px; height: 100px; overflow: auto'><p style='height: 900px'>Part</p></div>`;
                 knob.onmousedown = () => onmousemove = (event) => knob.style.left = event.clientX - 10 + 'px'; onmouseup = () => onmousemove = null"
            ));
        };
        show(&old, 200, 0);
        show(&new, 400, 60);
        let drag = |from: Spot, to: f32| {
            old.do_in_both(&new, Gesture::Press(1), from).unwrap();
            for step in 1..=4 {
                let x = from.x + (to - from.x) * step as f32 / 4.;
                old.do_in_both(&new, Gesture::Move(true), Spot { x, ..from })
                    .unwrap();
            }
            old.do_in_both(&new, Gesture::Release(1), Spot { x: to, ..from })
                .unwrap();
        };

        // The field stays where it is, and is wider in the new version.
        let field = old.spot_of("document.querySelector('input')");
        drag(Spot { x: 10., ..field }, 150.);
        let value = |opened: &Opened| {
            opened
                .find("Number(document.querySelector('input').value)")
                .as_f64()
                .unwrap()
        };
        assert!((value(&old) - 75.).abs() < 6., "{}", value(&old));
        assert!((value(&new) - value(&old)).abs() < 6., "{}", value(&new));

        // This one moves along with the mouse.
        drag(old.spot_of("knob"), 160.);
        old.wait_for("knob.style.left", "150px");
        new.wait_for("knob.style.left", "150px");

        let part = old.spot_of("part");
        old.do_in_both(&new, Gesture::Scroll(0., 120.), part)
            .unwrap();
        new.wait_for("part.scrollTop", 120);

        // Back to where it started, so both are where they were.
        let knob = old.spot_of("knob");
        let there = Spot {
            x: knob.x + 50.,
            ..knob
        };
        old.do_in_both(&new, Gesture::Press(1), knob).unwrap();
        old.do_in_both(&new, Gesture::Move(true), there).unwrap();
        new.wait_for("knob.style.left", "200px");
        old.do_in_both(&new, Gesture::Release(1), knob).unwrap();
        new.wait_for("knob.style.left", "150px");
    }

    #[test]
    fn a_row_is_found_in_a_part_that_can_have_the_focus() {
        let (old, new) = Opened::two();
        let show = |opened: &Opened, top: usize| {
            opened.find(&format!(
                "document.body.innerHTML = `<main id=app role=main tabindex=0><div style='height: {top}px'></div>
                 <div class=row>First</div><div class=row>Second</div></main>`;
                 clicked = ''; document.querySelectorAll('.row').forEach((row) => {{
                   row.style.cssText = 'height: 50px; cursor: pointer'; row.onclick = () => clicked += row.textContent }})"
            ));
        };
        show(&old, 0);
        show(&new, 50);

        old.click_in_both(&new, "document.querySelectorAll('.row')[1]");

        old.wait_for("clicked", "Second");
        new.wait_for("clicked", "Second");
    }

    #[test]
    fn a_button_inside_of_a_component_is_not_mixed_up_with_one_outside() {
        let (old, new) = Opened::two();
        let show = |opened: &Opened, has_part: bool| {
            opened.find(&format!(
                "document.body.innerHTML = '<button style=\"position: static\" onclick=\"clicked = `outside`\">Delete</button><div id=host></div>'; clicked = '';
                 if ({has_part}) {{
                   host.attachShadow({{ mode: 'open' }}).innerHTML = '<button>Delete</button>';
                   inside = host.shadowRoot.querySelector('button'); inside.onclick = () => clicked = 'inside' }}"
            ));
        };
        show(&old, true);
        show(&new, true);
        old.click_in_both(&new, "inside");
        new.wait_for("clicked", "inside");

        show(&new, false);
        let spot = old.spot_of("inside");
        assert_eq!(old.do_in_both(&new, Gesture::Press(1), spot), None);
        assert_eq!(new.find("clicked"), "");
    }

    #[test]
    fn typing_after_a_lost_click_is_not_done() {
        let (old, new) = Opened::two();
        old.find("document.body.innerHTML = '<input id=first style=\"position: static\"><input id=second style=\"position: static\">'");
        new.find("document.body.innerHTML = '<input id=first style=\"position: static\">'");
        let letter = |text: &str| new.page.follow_input(&Input::Text(text.to_owned()));

        old.click_in_both(&new, "first");
        letter("a");
        let second = old.spot_of("second");
        assert_eq!(old.do_in_both(&new, Gesture::Press(1), second), None);
        letter("b");
        old.click_in_both(&new, "first");
        letter("c");

        // The page can still be busy with the last letter.
        new.wait_for("first.value", "ac");
    }

    #[test]
    fn a_page_inside_of_the_page_does_not_change_its_address() {
        let opened = Opened::new();
        opened.find("frame = document.createElement('iframe'); document.body.append(frame); frame.contentWindow.location.hash = 'inside'");
        opened.wait_for("frame.contentWindow.location.hash", "#inside");
        opened.find("location.hash = 'here'");

        let address = loop {
            if let LiveEvent::Address(address) = opened.events.recv().unwrap()
                && address.contains('#')
            {
                break address;
            }
        };
        assert!(address.ends_with("#here"), "{address}");
    }

    #[test]
    fn what_is_off_screen_in_the_other_version_still_scrolls() {
        let (old, new) = Opened::two();
        let show = |opened: &Opened, top: usize| {
            opened.find(&format!(
                "document.body.innerHTML = `<div style='height: {top}px'></div><p id=text style='height: 100px'>Text</p><div style='height: 5000px'></div>`"
            ));
        };
        show(&old, 0);
        show(&new, 2000);

        let text = old.spot_of("text");
        old.do_in_both(&new, Gesture::Scroll(0., 120.), text)
            .unwrap();

        new.wait_for("scrollY", 120);
    }

    fn texts() -> ComparisonTexts {
        ComparisonTexts {
            before: "Before".to_owned(),
            now: "Now".to_owned(),
            missing: "Not here".to_owned(),
        }
    }

    /// In pixels of the picture.
    fn png_size(picture: &[u8]) -> (u32, u32) {
        let number = |from: usize| u32::from_be_bytes(picture[from..from + 4].try_into().unwrap());
        (number(16), number(20))
    }

    #[test]
    fn a_shot_is_sharp_and_leaves_the_page_as_it_is() {
        let opened = Opened::new();
        opened
            .find("times = 0; onresize = () => times++; onscroll = () => times++; scrollTo(0, 50)");
        opened.wait_for("times", 1);
        let size = |part: &ShotPart| {
            let shot = opened.page.take_shot(part, SHARP).unwrap().unwrap();
            png_size(&STANDARD.decode(shot.picture()).unwrap())
        };

        // Without the scroll bar.
        assert_eq!(size(&ShotPart::Visible), (1568, 1200));
        let button = opened
            .page
            .point_at(opened.spot_of("document.querySelector('input')"));
        assert_eq!(size(&ShotPart::Element(button.unwrap())), (400, 100));

        thread::sleep(Duration::from_millis(300));
        opened.wait_for(
            "[times, scrollY, innerWidth, innerHeight].join()",
            "1,50,800,600",
        );

        // Also what is not on screen.
        let (width, height) = size(&ShotPart::Whole);
        assert!(width == 1568 && height > 10_000, "{width} x {height}");
        let small = Sharpness {
            wanted: 2.,
            longest_side: 2000.,
        };
        let small = opened
            .page
            .take_shot(&ShotPart::Whole, small)
            .unwrap()
            .unwrap();
        assert_eq!(png_size(&STANDARD.decode(small.picture()).unwrap()).1, 2000);
    }

    #[test]
    fn both_versions_are_drawn_in_one_picture() {
        let opened = Opened::new();
        let shot = opened.page.take_shot(&ShotPart::Visible, SHARP).unwrap();
        let draw = |kind, before: Option<&Shot>| {
            let how = Comparison {
                kind,
                strength: 0.5,
                sharpness: SHARP,
            };
            let picture = opened
                .page
                .compare_shots(before, shot.as_ref(), &how, &texts());
            png_size(&picture.unwrap())
        };

        // The titles, and room around it.
        let (wide, low) = draw(ComparisonKind::SideBySide, shot.as_ref());
        assert!(wide > 3200 && low < 1400, "{wide} x {low}");
        let (narrow, high) = draw(ComparisonKind::Stacked, shot.as_ref());
        assert!(narrow < 1800 && high > 2400, "{narrow} x {high}");
        for kind in [
            ComparisonKind::Slider,
            ComparisonKind::Overlay,
            ComparisonKind::Difference,
        ] {
            assert_eq!(draw(kind, shot.as_ref()), (narrow, low));
        }
        assert!(draw(ComparisonKind::Slider, None).0 > 1600);

        // What draws it is no page of the app.
        opened.wait_for("location.pathname", "/");
        opened.wait_for("document.title", "none");
    }

    #[test]
    fn selected_text_can_be_copied_but_no_password() {
        let opened = Opened::new();
        opened.find("field = document.querySelector('input'); field.value = 'some text'; field.focus(); field.setSelectionRange(5, 9)");
        assert_eq!(opened.page.selected_text(), "text");
        opened.find("field.type = 'password'; field.select()");
        assert_eq!(opened.page.selected_text(), "");
        opened.find("field.blur(); getSelection().selectAllChildren(document.querySelector('a'))");
        assert_eq!(opened.page.selected_text(), "Second page");
    }

    #[test]
    fn the_user_can_go_to_another_page_and_back() {
        let opened = Opened::new();

        assert!(!opened.page.can_go_back());
        opened.page.go_back().unwrap();
        opened.wait_for("location.pathname", "/");
        opened.click(205.);
        opened.wait_for("location.pathname", "/second");
        assert!(opened.page.can_go_back());
        opened.page.go_back().unwrap();
        opened.wait_for("location.pathname", "/");

        drop(opened.page);
        let events: Vec<LiveEvent> = opened.events.iter().collect();
        assert!(matches!(events.last(), Some(LiveEvent::Ended)));
        let is_picture = |event: &LiveEvent| {
            // How every JPEG starts.
            matches!(event, LiveEvent::Picture(picture) if picture.starts_with(&[0xff, 0xd8]))
        };
        assert!(events.iter().any(is_picture));
        let addresses = events.iter().filter_map(|event| match event {
            LiveEvent::Address(address) => address.split_once("//")?.1.split_once('/'),
            _ => None,
        });
        let paths: Vec<&str> = addresses.map(|(_, path)| path).collect();
        assert_eq!(paths, ["", "second", ""]);
    }
}
