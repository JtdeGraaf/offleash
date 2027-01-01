//! What the user points at in a page: a button, a list to choose from, or selected text.

use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::spot::Spot;
use crate::web_apps::connection::lock;
use crate::web_apps::keys::Key;
use crate::web_apps::live::{Input, LivePage, TIME_BETWEEN_TRIES};

const FUNCTIONS: &str = include_str!("page.js");
const FUNCTIONS_FOR_AGENTS: &str = include_str!("agent.js");

/// The other version can still be busy with what came before, such as opening a list.
const LONGEST_SEARCH: Duration = Duration::from_millis(500);

/// How to find something again, also in the other version. It only means something to `page.js`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Target(Value);

/// What the mouse does, to do on the same thing in the other version.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    /// Whether the button is down.
    Move(bool),
    /// The number of clicks right after each other, from one.
    Press(usize),
    Release(usize),
    /// How far, to the right and down.
    Scroll(f32, f32),
}

/// Where the button went down in this version, after the user pressed it in the other one.
#[derive(Debug, Clone)]
pub struct Pressed {
    target: Target,
    start: Spot,
    last: Spot,
}

impl Target {
    /// Where the mouse was in the page that it comes from.
    fn at(&self) -> Option<Spot> {
        serde_json::from_value(self.0["at"].clone()).ok()
    }

    /// It is the same thing, but it moved along with the mouse.
    fn is_dragged_from(&self, start: &Self) -> bool {
        self.0["ways"] == start.0["ways"] && self.0["from"] != start.0["from"]
    }
}

impl Pressed {
    /// As far from where it started as in the other version.
    fn moved_to(&self, target: Option<&Target>) -> Spot {
        let start = self.target.at();
        match (start, target.and_then(Target::at)) {
            (Some(from), Some(to)) => Spot {
                x: self.start.x + to.x - from.x,
                y: self.start.y + to.y - from.y,
            },
            _ => self.last,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Pointed {
    pub target: Target,
    /// Null for anything but a list to choose from. The browser draws the list outside of the page, so nobody sees it.
    pub choices: Option<Choices>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Choices {
    /// Below what the user clicked.
    pub spot: Spot,
    pub options: Vec<Choice>,
    /// The place in `options`. Below zero when nothing is chosen.
    pub chosen: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Choice {
    pub text: String,
    pub can_be_chosen: bool,
}

/// Calls a function of `page.js`.
pub(super) fn script_for(function: &str, arguments: &[Value]) -> String {
    let arguments: Vec<String> = arguments.iter().map(Value::to_string).collect();
    format!("{}.{function}({})", FUNCTIONS.trim(), arguments.join(", "))
}

/// Calls a function of `agent.js`.
pub(super) fn script_for_agent(function: &str, arguments: &[Value]) -> String {
    let script = script_for(function, arguments);
    let (page, call) = script.split_at(FUNCTIONS.trim().len());
    format!("{}({page}){call}", FUNCTIONS_FOR_AGENTS.trim())
}

/// Something on the page, and where it is on screen.
#[derive(Debug, Clone, Deserialize)]
pub struct Seen {
    pub target: Target,
    pub place: Place,
}

/// From the top left of the screen, in pixels of the page.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LivePage {
    /// Tells what is there. A list to choose from is not pressed, because the user chooses from `choices`.
    pub fn press(&self, spot: Spot, clicks: usize) -> Option<Pointed> {
        let pointed: Option<Pointed> = self.call("pointAt", &[json!(spot.x), json!(spot.y)]);
        let has_choices = pointed.as_ref().is_some_and(|one| one.choices.is_some());
        self.lose(false);
        if !has_choices {
            self.send(&Input::Press(spot, clicks));
        }
        pointed
    }

    /// What is there, without doing anything.
    pub fn point_at(&self, spot: Spot) -> Option<Target> {
        let pointed: Option<Pointed> = self.call("pointAt", &[json!(spot.x), json!(spot.y)]);
        pointed.map(|pointed| pointed.target)
    }

    /// What the user sees there, to choose it instead of using it.
    pub fn pick_at(&self, spot: Spot) -> Option<Seen> {
        self.call("pickAt", &[json!(spot.x), json!(spot.y)])
    }

    /// Does the same on the same thing, and tells where. Null when it is not surely here, and then nothing is done.
    /// `target` is null when the other version has nothing there.
    pub fn follow(&self, gesture: Gesture, target: Option<&Target>) -> Option<Spot> {
        match gesture {
            Gesture::Press(clicks) => {
                self.let_go();
                let found = target.and_then(|target| Some((target, self.search(target)?)));
                self.lose(found.is_none());
                let (target, spot) = found?;
                self.press_on(target, spot, clicks);
                Some(spot)
            }
            // What was pressed always has to be let go, and what was not never.
            Gesture::Release(clicks) => {
                let pressed = lock(&self.pressed).take()?;
                let spot = self.drag_to(&pressed, target);
                if spot != pressed.last {
                    self.send(&Input::Move(spot, true));
                }
                self.send(&Input::Release(spot, clicks));
                Some(spot)
            }
            Gesture::Move(true) => {
                let mut pressed = lock(&self.pressed);
                let pressed = pressed.as_mut()?;
                pressed.last = self.drag_to(pressed, target);
                self.send(&Input::Move(pressed.last, true));
                Some(pressed.last)
            }
            Gesture::Move(false) => {
                let spot = self.find(target?, false)?;
                self.send(&Input::Move(spot, false));
                Some(spot)
            }
            Gesture::Scroll(right, down) => {
                let spot = self.call("scrollSpotOf", &[json!(target?)])?;
                self.send(&Input::Scroll(spot, right, down));
                Some(spot)
            }
        }
    }

    pub(super) fn press_on(&self, target: &Target, spot: Spot, clicks: usize) {
        self.let_go();
        // Some lists only open under a mouse that came there.
        self.send(&Input::Move(spot, false));
        self.send(&Input::Press(spot, clicks));
        *lock(&self.pressed) = Some(Box::new(Pressed {
            target: target.clone(),
            start: spot,
            last: spot,
        }));
    }

    /// The button can still be down when the other version never told that it went up.
    fn let_go(&self) {
        let pressed = lock(&self.pressed).take();
        if let Some(pressed) = pressed {
            self.send(&Input::Release(pressed.last, 1));
        }
    }

    /// Whether the last click of the other version was not done here.
    pub fn lose(&self, is_lost: bool) {
        self.is_lost.store(is_lost, Ordering::Relaxed);
    }

    /// Does what the user did in the other version. What they type is only for what they clicked.
    pub fn follow_input(&self, input: &Input) {
        let is_typing = matches!(input, Input::Text(_) | Input::Key(_));
        if !(is_typing && self.is_lost.load(Ordering::Relaxed)) {
            self.send(input);
        }
    }

    /// Something that moves along with the mouse, such as the knob of a slider, is still where it was in this version.
    fn drag_to(&self, pressed: &Pressed, target: Option<&Target>) -> Spot {
        // What opened under a mouse that didn't move is not what the user pointed at. It can also be back where it was.
        if target.is_some_and(|target| target.at() == pressed.target.at()) {
            return pressed.start;
        }
        let other = target.filter(|one| !one.is_dragged_from(&pressed.target));
        let found = other.and_then(|target| self.find(target, false));
        found.unwrap_or_else(|| pressed.moved_to(target))
    }

    fn search(&self, target: &Target) -> Option<Spot> {
        let started = Instant::now();
        loop {
            let found = self.find(target, true);
            if found.is_some() || started.elapsed() > LONGEST_SEARCH {
                return found;
            }
            thread::sleep(TIME_BETWEEN_TRIES);
        }
    }

    fn find(&self, target: &Target, may_scroll: bool) -> Option<Spot> {
        self.call("spotOf", &[json!(target), json!(may_scroll)])
    }

    /// What is there, to read, such as `<button id="buy">Buy`. Empty for the page itself.
    pub fn describe(&self, spot: Spot) -> String {
        self.call("describeAt", &[json!(spot.x), json!(spot.y)])
            .unwrap_or_default()
    }

    /// False when there is no such choice here.
    pub fn choose(&self, target: &Target, text: &str) -> bool {
        self.call("choose", &[json!(target), json!(text)])
            .unwrap_or_default()
    }

    /// Empty when nothing is selected. A password stays in the page.
    pub fn selected_text(&self) -> String {
        self.call("selectedText", &[]).unwrap_or_default()
    }

    /// Gives back the text that was selected, and takes it out of the page. Empty when nothing was.
    pub fn cut(&self) -> String {
        let text = self.selected_text();
        if !text.is_empty() {
            self.send(&Input::Key(Key::new("delete")));
        }
        text
    }

    /// Null when the page has no answer, such as while it is loading.
    pub(super) fn call<T: DeserializeOwned>(
        &self,
        function: &str,
        arguments: &[Value],
    ) -> Option<T> {
        let asked = json!({ "expression": script_for(function, arguments), "returnByValue": true });
        let mut answer = self.ask("Runtime.evaluate", asked).ok()?;
        serde_json::from_value(answer["result"]["value"].take()).ok()
    }
}
