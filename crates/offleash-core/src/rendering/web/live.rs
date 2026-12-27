//! A page of a web app that the user can use. It runs in a browser that nobody sees, and its pictures are shown elsewhere.

use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::rendering::RenderingError;
use crate::rendering::running::failed;
use crate::rendering::web::connection::{Connection, Event, Running};
use crate::rendering::web::keys::Key;

const LONGEST_START: Duration = Duration::from_secs(15);
const TIME_BETWEEN_TRIES: Duration = Duration::from_millis(50);
const PICTURE_QUALITY: u8 = 85;

/// In pixels of the page, from its top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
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
    /// The browser stopped.
    Ended,
}

pub type Listener = Box<dyn FnMut(LiveEvent) + Send>;

pub struct LivePage {
    browser: Connection,
    /// How the browser calls the page.
    session: String,
    _running: Running,
}

impl LivePage {
    /// `name` is what the user calls the browser. `listen` is called on another thread, and the next picture waits for it.
    pub fn open(
        name: &str,
        command: Command,
        address: &str,
        size: (usize, usize),
        listen: Listener,
    ) -> Result<Self, RenderingError> {
        let started = Connection::start(command, follow(listen));
        let (browser, running) = started.map_err(|error| failed(name, &error.to_string()))?;
        let session = find_page(&browser).map_err(|reason| failed(name, &reason))?;
        let page = Self {
            browser,
            session,
            _running: running,
        };
        page.show(address, size)
            .map_err(|reason| failed(name, &reason))?;
        Ok(page)
    }

    fn show(&self, address: &str, (width, height): (usize, usize)) -> Result<(), String> {
        let size =
            json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": false });
        self.ask("Emulation.setDeviceMetricsOverride", size)?;
        // Without it the page thinks that the user is somewhere else.
        self.ask(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
        )?;
        self.ask("Page.enable", json!({}))?;
        let pictures = json!({ "format": "jpeg", "quality": PICTURE_QUALITY, "maxWidth": width, "maxHeight": height });
        self.ask("Page.startScreencast", pictures)?;
        self.go_to(address)
    }

    pub fn go_to(&self, address: &str) -> Result<(), String> {
        let answer = self.ask("Page.navigate", json!({ "url": address }))?;
        match answer["errorText"].as_str() {
            Some(reason) => Err(reason.to_owned()),
            None => Ok(()),
        }
    }

    /// Stays where it is on the first page.
    pub fn go_back(&self) -> Result<(), String> {
        let history = self.ask("Page.getNavigationHistory", json!({}))?;
        let current = history["currentIndex"].as_u64().unwrap_or_default() as usize;
        // The browser starts with an empty page.
        let earlier = current.checked_sub(1).filter(|earlier| *earlier > 0);
        if let Some(earlier) = earlier {
            let entry = &history["entries"][earlier]["id"];
            self.ask("Page.navigateToHistoryEntry", json!({ "entryId": entry }))?;
        }
        Ok(())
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

    /// A single letter is a key, because some pages listen to keys.
    fn write(&self, text: &str) {
        let mut letters = text.chars();
        let (Some(letter), None) = (letters.next(), letters.next()) else {
            return self.tell("Input.insertText", json!({ "text": text }));
        };
        let code = Some(letter.to_ascii_uppercase()).filter(|code| code.is_ascii_alphanumeric());
        let code = code.map_or(0, u32::from);
        let down =
            json!({ "type": "keyDown", "key": text, "text": text, "windowsVirtualKeyCode": code });
        self.tell("Input.dispatchKeyEvent", down);
        let up = json!({ "type": "keyUp", "key": text, "windowsVirtualKeyCode": code });
        self.tell("Input.dispatchKeyEvent", up);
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

    fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        self.browser.ask(Some(&self.session), method, params)
    }

    fn tell(&self, method: &str, params: Value) {
        self.browser.tell(&self.session, method, params);
    }
}

/// The browser needs a moment before it has a page.
fn find_page(browser: &Connection) -> Result<String, String> {
    let started = Instant::now();
    loop {
        let found = browser.ask(None, "Target.getTargets", json!({}))?;
        let mut targets = found["targetInfos"].as_array().into_iter().flatten();
        if let Some(page) = targets.find(|target| target["type"] == "page") {
            let page = json!({ "targetId": page["targetId"], "flatten": true });
            let attached = browser.ask(None, "Target.attachToTarget", page)?;
            let session = attached["sessionId"].as_str();
            return session
                .map(str::to_owned)
                .ok_or_else(|| "it has no page".to_owned());
        }
        if started.elapsed() > LONGEST_START {
            return Err("it opened no page".to_owned());
        }
        thread::sleep(TIME_BETWEEN_TRIES);
    }
}

fn follow(mut listen: Listener) -> impl FnMut(&Connection, Option<Event>) + Send {
    move |browser, event| {
        let Some(Event {
            session,
            method,
            params,
        }) = event
        else {
            return listen(LiveEvent::Ended);
        };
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
                if let Some(address) = params["frame"]["url"].as_str() {
                    listen(LiveEvent::Address(address.to_owned()));
                }
            }
            "Page.navigatedWithinDocument" => {
                if let Some(address) = params["url"].as_str() {
                    listen(LiveEvent::Address(address.to_owned()));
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
    use std::sync::mpsc::{self, Receiver};

    use tempfile::TempDir;

    use super::*;
    use crate::program::hidden_command;
    use crate::rendering::programs::find_first;
    use crate::settings::SettingsFile;

    const PAGE: &str = "<title>none</title><style>body { margin: 0 } button, input { position: absolute; left: 0; width: 200px; height: 50px }</style>\
        <button onclick='document.title += \" clicked\"'>Click</button>\
        <input style='top: 100px' oninput='document.title = value' onkeydown='if (key(event)) document.title += \" \" + key(event)'>\
        <a style='position: absolute; top: 200px' href='/second'>Second page</a><p style='height: 5000px'>\
        <script>const key = (event) => event.key.length > 1 || event.ctrlKey ? event.key : ''</script>";

    struct Opened {
        page: LivePage,
        events: Receiver<LiveEvent>,
        _profile: TempDir,
    }

    impl Opened {
        fn new() -> Self {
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
                "--disable-gpu",
                "--no-first-run",
                &folder,
                "about:blank",
            ]);
            let (sender, events) = mpsc::channel();
            // The test can be over.
            let listen = Box::new(move |event| sender.send(event).unwrap_or_default());
            let page = LivePage::open("browser", command, &address, (800, 600), listen).unwrap();
            let opened = Self {
                page,
                events,
                _profile: profile,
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
    fn the_user_can_go_to_another_page_and_back() {
        let opened = Opened::new();

        opened.page.go_back().unwrap();
        opened.wait_for("location.pathname", "/");
        opened.click(205.);
        opened.wait_for("location.pathname", "/second");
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
