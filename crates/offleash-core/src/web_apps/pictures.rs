//! Makes pictures of whole pages, also of what is further down than a screen.
//!
//! Two pictures of the same page have to be exactly the same. So the page gets a clock that runs ahead while nothing
//! happens and waits for the network, and its animations are stopped.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::running::RunningError;
use crate::running::failed;
use crate::settings::WebSettings;
use crate::web_apps::connection::{Answer, Connection, Event, Running, lock};
use crate::web_apps::elements::script_for;
use crate::web_apps::live::{LONGEST_SWITCH, TIME_BETWEEN_TRIES};
use crate::web_apps::starting::{Start, Started};

/// In milliseconds on the clock of the page.
const TIME_TO_LOAD: u32 = 15_000;
const TIME_TO_ACT: u32 = 200;
const TIME_TO_APPEAR: u32 = 3_000;
/// Before the clock gets started again.
const LONGEST_DRAWING: Duration = Duration::from_millis(500);
/// Without both of these, a busy PC can give a picture with parts that are not drawn yet. Two of the same in a row are
/// finished, but some pages never stop changing.
const MOST_TRIES: usize = 5;
const DRAW_EVERYTHING_FIRST: &str = "--run-all-compositor-stages-before-draw";

/// How a browser draws the pages.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Drawing {
    /// Never half, but the browser can stop drawing when a page goes to another one by itself.
    Everything,
    /// Also works for those pages, but a part can be missing on a busy PC.
    Anything,
}

#[derive(Default)]
struct OpenPage {
    /// The first one.
    error: Option<String>,
    /// More than once when the page went to another one by itself.
    times_opened: usize,
}

/// Why a picture may not show what the user expects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageProblem {
    /// The page went to this address by itself, such as to sign in.
    WentTo(String),
    /// The page shows a field for a password.
    AsksToSignIn,
    /// What the server answered, such as 404.
    Status(u16),
    /// What went wrong in the code of the page.
    Error(String),
    /// Nobody answers at the address. What the browser says about it, such as `net::ERR_CONNECTION_REFUSED`.
    NoAnswer(String),
    /// There is no picture, because the page was still busy after this many seconds.
    NeverReady(u64),
}

/// What `page.js` tells about a page that was opened.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct HowItEnded {
    /// Null when it is still where it was asked for.
    elsewhere: Option<String>,
    /// Zero when the browser doesn't know.
    status: u16,
    asks_password: bool,
}

pub struct PageOnPicture {
    /// A PNG. Null when the page was never ready for one.
    pub picture: Option<Vec<u8>>,
    pub problem: Option<PageProblem>,
}

impl PageOnPicture {
    pub fn without(problem: PageProblem) -> Self {
        Self {
            picture: None,
            problem: Some(problem),
        }
    }
}

/// Of one version.
#[derive(Default)]
pub struct MadePictures {
    /// Empty for a version that has no such app.
    pub pages: Vec<PageOnPicture>,
    /// What a deployed app answers at the page that has its commit. Null when it doesn't tell.
    pub about_commit: Option<String>,
}

/// One browser, for all pages of a version.
pub struct PictureMaker {
    /// What the user calls the browser.
    name: String,
    browser: Connection,
    session: String,
    drawing: Drawing,
    time_is_up: Receiver<()>,
    page: Arc<Mutex<OpenPage>>,
    longest: Duration,
    _running: Running,
}

impl PictureMaker {
    pub fn start(mut start: Start, drawing: Drawing) -> Result<Self, RunningError> {
        if drawing == Drawing::Everything {
            start.command.arg(DRAW_EVERYTHING_FIRST);
        }
        let (sender, time_is_up) = mpsc::channel();
        let page = Arc::default();
        let longest = start.longest_answer;
        let Started {
            name,
            log: _,
            browser,
            session,
            running,
        } = start.open(follow(sender, Arc::clone(&page)))?;
        let maker = Self {
            name,
            browser,
            session,
            drawing,
            time_is_up,
            page,
            longest,
            _running: running,
        };
        maker.told(maker.ask("Page.enable", json!({})))?;
        maker.told(maker.ask("Runtime.enable", json!({})))?;
        let hidden = json!({ "hidden": true });
        maker.told(maker.ask("Emulation.setScrollbarsHidden", hidden))?;
        // It stops again right away, so the first page starts without a head start.
        maker.run_clock(TIME_TO_ACT)?;
        Ok(maker)
    }

    /// Without a picture when this browser can't be trusted with the page. It is of no use any more then.
    pub fn make(
        &self,
        address: &str,
        web: &WebSettings,
    ) -> Result<Option<PageOnPicture>, RunningError> {
        let made = self.open_and_draw(address, web);
        if self.can_stop_drawing() {
            return Ok(None);
        }
        made.map(Some)
    }

    /// What the app of the open page answers at this address. Null when it answers nothing to read.
    pub fn read(&self, address: &str) -> Option<String> {
        let read = self.call("readFrom", &[json!(address)]).ok()?;
        read.as_str().map(ToOwned::to_owned)
    }

    fn can_stop_drawing(&self) -> bool {
        self.drawing == Drawing::Everything && lock(&self.page).times_opened > 1
    }

    fn open_and_draw(
        &self,
        address: &str,
        web: &WebSettings,
    ) -> Result<PageOnPicture, RunningError> {
        self.resize(web.width, web.height)?;
        *lock(&self.page) = OpenPage::default();
        let opened = self.told(self.ask("Page.navigate", json!({ "url": address })))?;
        if let Some(reason) = opened["errorText"].as_str() {
            return Ok(PageOnPicture::without(PageProblem::NoAnswer(
                reason.to_owned(),
            )));
        }
        self.run_clock(TIME_TO_LOAD)?;
        self.show_everything(web)?;
        self.call("stopMoving", &[])?;
        let ended = self.call("howItEnded", &[json!(address)])?;
        let picture = self.take_picture(web)?;
        let ended = serde_json::from_value(ended);
        let ended = ended.map_err(|error| failed(&self.name, &error.to_string()))?;
        let problem = find_problem(ended, lock(&self.page).error.take());
        Ok(PageOnPicture {
            picture: Some(picture),
            problem,
        })
    }

    /// Some parts only appear after scrolling to them, and some pages scroll inside of a part.
    fn show_everything(&self, web: &WebSettings) -> Result<(), RunningError> {
        let mut top = 0;
        while top < web.compared_height {
            let height = self.call("showFrom", &[json!(top)])?;
            top += web.height.max(1);
            if top as u64 >= height.as_u64().unwrap_or_default() {
                break;
            }
        }
        self.call("showFrom", &[json!(0)])?;
        let hidden = self.call("hiddenHeight", &[])?;
        let hidden = hidden.as_u64().unwrap_or_default() as usize;
        if hidden > 0 {
            self.resize(web.width, web.compared_height.min(web.height + hidden))?;
        }
        self.run_clock(TIME_TO_APPEAR)
    }

    fn resize(&self, width: usize, height: usize) -> Result<(), RunningError> {
        let size =
            json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": false });
        self.told(self.ask("Emulation.setDeviceMetricsOverride", size))?;
        Ok(())
    }

    /// It stops by itself. Until then it skips the time in which the page only waits, except for the network.
    fn run_clock(&self, milliseconds: u32) -> Result<(), RunningError> {
        let started = Instant::now();
        let time = json!({ "policy": "pauseIfNetworkFetchesPending", "budget": milliseconds });
        loop {
            match self.ask("Emulation.setVirtualTimePolicy", time.clone()) {
                // For a moment there is no page, while it goes to another one.
                Err(_) if started.elapsed() < LONGEST_SWITCH => thread::sleep(TIME_BETWEEN_TRIES),
                answer => {
                    self.told(answer)?;
                    break;
                }
            }
        }
        let waited = self.time_is_up.recv_timeout(self.longest);
        waited.map_err(|_| self.too_slow())
    }

    fn take_picture(&self, web: &WebSettings) -> Result<Vec<u8>, RunningError> {
        let page = self.told(self.ask("Page.getLayoutMetrics", json!({})))?;
        let height = page["cssContentSize"]["height"]
            .as_f64()
            .unwrap_or_default();
        let height = height
            .min(web.compared_height as f64)
            .max(web.height as f64);
        let part = json!({ "x": 0, "y": 0, "width": web.width, "height": height, "scale": 1 });
        let whole = json!({ "format": "png", "captureBeyondViewport": true, "clip": part });
        let mut picture = self.capture(whole.clone())?;
        for _ in 0..MOST_TRIES {
            let next = self.capture(whole.clone())?;
            let is_finished = next == picture;
            picture = next;
            if is_finished {
                break;
            }
        }
        let picture = STANDARD.decode(picture["data"].as_str().unwrap_or_default());
        picture.map_err(|error| failed(&self.name, &error.to_string()))
    }

    /// The browser only draws while the clock runs, so the clock gets started until the picture is there.
    fn capture(&self, how: Value) -> Result<Value, RunningError> {
        let started = Instant::now();
        let picture = self.ask_ahead("Page.captureScreenshot", how)?;
        loop {
            self.run_clock(TIME_TO_ACT)?;
            if let Ok(picture) = picture.recv_timeout(LONGEST_DRAWING) {
                return self.told(picture);
            }
            if self.can_stop_drawing() || started.elapsed() > self.longest {
                return Err(self.too_slow());
            }
        }
    }

    /// The page can wait until it is drawn, and it is only drawn for a picture.
    fn call(&self, function: &str, arguments: &[Value]) -> Result<Value, RunningError> {
        let started = Instant::now();
        let script = script_for(function, arguments);
        let asked = json!({ "expression": script, "awaitPromise": true, "returnByValue": true });
        let answer = self.ask_ahead("Runtime.evaluate", asked)?;
        while started.elapsed() < self.longest {
            self.capture(json!({ "format": "jpeg", "quality": 1 }))?;
            if let Ok(answer) = answer.try_recv() {
                return Ok(self.told(answer)?["result"]["value"].take());
            }
        }
        Err(self.too_slow())
    }

    fn ask_ahead(&self, method: &str, params: Value) -> Result<Receiver<Answer>, RunningError> {
        let asked = self.browser.ask_ahead(Some(&self.session), method, params);
        self.told(asked)
    }

    fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        self.browser.ask(Some(&self.session), method, params)
    }

    fn too_slow(&self) -> RunningError {
        RunningError::TooSlow(self.name.clone(), self.longest.as_secs())
    }

    fn told<T>(&self, answer: Result<T, String>) -> Result<T, RunningError> {
        answer.map_err(|reason| failed(&self.name, &reason))
    }
}

/// The one that explains the others.
fn find_problem(ended: HowItEnded, error: Option<String>) -> Option<PageProblem> {
    let went_to = ended.elsewhere.map(PageProblem::WentTo);
    let status = (ended.status >= 400).then_some(PageProblem::Status(ended.status));
    let sign_in = ended.asks_password.then_some(PageProblem::AsksToSignIn);
    let error = error.map(PageProblem::Error);
    went_to.or(status).or(sign_in).or(error)
}

/// `about` is what the browser tells about an error that the page did not handle.
pub(super) fn read_error(about: &Value) -> String {
    let said = about["exception"]["description"].as_str();
    let said = said.or_else(|| about["exception"]["value"].as_str());
    let said = said.or_else(|| about["text"].as_str());
    // The lines below it tell where in the code it was.
    let first = said.and_then(|said| said.lines().next());
    first.unwrap_or_default().to_owned()
}

fn follow(
    time_is_up: Sender<()>,
    page: Arc<Mutex<OpenPage>>,
) -> impl FnMut(&Connection, Option<Event>) + Send {
    move |browser, event| {
        let Some(event) = event else {
            return;
        };
        match event.method.as_str() {
            "Emulation.virtualTimeBudgetExpired" => {
                // Nobody waits any more after it took too long.
                let _ = time_is_up.send(());
            }
            "Runtime.exceptionThrown" => {
                let said = read_error(&event.params["exceptionDetails"]);
                lock(&page).error.get_or_insert(said);
            }
            // A page inside of the page has a parent.
            "Page.frameNavigated" if event.params["frame"]["parentId"].is_null() => {
                lock(&page).times_opened += 1;
            }
            // The page waits for an answer, and nobody is there to say yes.
            "Page.javascriptDialogOpening" => {
                let answer = json!({ "accept": event.params["type"] == "beforeunload" });
                browser.tell(&event.session, "Page.handleJavaScriptDialog", answer);
            }
            _ => {}
        }
    }
}
