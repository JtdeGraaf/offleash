//! Lets an agent use a page. It names what it wants by the text that is on it, just as people do.

use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::spot::Spot;
use crate::web_apps::elements::{Gesture, Pointed};
use crate::web_apps::keys::Key;
use crate::web_apps::live::{Input, LivePage, TIME_BETWEEN_TRIES};

/// Such as a list that is still opening.
const LONGEST_SEARCH: Duration = Duration::from_secs(3);
const LONGEST_LOADING: Duration = Duration::from_secs(10);
/// After an action, a page needs a moment to show what it did.
const TIME_TO_REACT: Duration = Duration::from_millis(400);

/// `on` is the text or the label of something on the page, or else a CSS selector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Action {
    Click {
        on: String,
    },
    /// Moves the mouse there.
    Hover {
        on: String,
    },
    /// Chooses from a list that the browser draws itself.
    Choose {
        on: String,
        option: String,
    },
    /// In what has the focus, such as after a click on a field.
    Type(String),
    /// Such as `enter` or `ctrl-a`.
    Press(String),
    /// In pixels, down. Over the middle of the page.
    Scroll(f32),
    Back,
    Reload,
}

impl Action {
    /// Whether it leaves the app as it is. Loading a page again can send a form for the second time.
    pub fn only_looks(&self) -> bool {
        matches!(self, Self::Hover { .. } | Self::Scroll(_) | Self::Back)
    }
}

/// What `page.js` found for the text of an agent.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Matches {
    count: usize,
    /// Null unless there is one.
    pointed: Option<Pointed>,
    /// Where the mouse can get to it. Null when something lies over it.
    spot: Option<Spot>,
}

impl LivePage {
    /// Tells where the mouse is after it. The reason why it was not done is for the agent.
    pub fn act(&self, action: &Action) -> Result<Option<(Gesture, Spot)>, String> {
        let done = match action {
            Action::Click { on } => {
                let (pointed, spot) = self.find_named(on)?;
                let spot = spot.ok_or_else(|| format!("something lies over \"{on}\""))?;
                self.lose(false);
                self.press_on(&pointed.target, spot, 1);
                self.follow(Gesture::Release(1), None);
                Some((Gesture::Press(1), spot))
            }
            Action::Hover { on } => {
                let (_, spot) = self.find_named(on)?;
                let spot = spot.ok_or_else(|| format!("something lies over \"{on}\""))?;
                self.send(&Input::Move(spot, false));
                Some((Gesture::Move(false), spot))
            }
            Action::Choose { on, option } => {
                let target = self.find_named(on)?.0.target;
                if !self.choose(&target, option) {
                    return Err(format!("\"{on}\" has no choice \"{option}\""));
                }
                None
            }
            Action::Type(text) => {
                self.send(&Input::Text(text.clone()));
                None
            }
            Action::Press(key) => {
                let key = read_key(key).ok_or_else(|| format!("\"{key}\" is not a known key"))?;
                self.send(&Input::Key(key));
                None
            }
            Action::Scroll(down) => {
                let middle = self.call("middle", &[]);
                let middle = middle.ok_or("the page does not answer")?;
                self.send(&Input::Scroll(middle, 0., *down));
                None
            }
            Action::Back => self.go_back().map(|()| None)?,
            Action::Reload => self.reload().map(|()| None)?,
        };
        thread::sleep(TIME_TO_REACT);
        Ok(done)
    }

    fn find_named(&self, name: &str) -> Result<(Pointed, Option<Spot>), String> {
        let started = Instant::now();
        loop {
            let found: Option<Matches> = self.call("findNamed", &[json!(name)]);
            let count = match found {
                Some(Matches {
                    pointed: Some(pointed),
                    spot,
                    ..
                }) => return Ok((pointed, spot)),
                Some(Matches { count, .. }) => count,
                None => 0,
            };
            if started.elapsed() > LONGEST_SEARCH {
                return Err(match count {
                    0 => format!("there is no \"{name}\" on the page"),
                    count => format!("there are {count} of \"{name}\", so use a CSS selector"),
                });
            }
            thread::sleep(TIME_BETWEEN_TRIES);
        }
    }

    /// What people can read on the page, after it loaded. What is typed in fields is left out.
    pub fn read_text(&self) -> String {
        let started = Instant::now();
        loop {
            let read: Option<String> = self.call("readText", &[]);
            match read {
                Some(text) => return text,
                None if started.elapsed() > LONGEST_LOADING => return String::new(),
                None => thread::sleep(TIME_BETWEEN_TRIES),
            }
        }
    }
}

fn read_key(written: &str) -> Option<Key> {
    let written = written.to_lowercase().replace('+', "-");
    let mut parts: Vec<&str> = written.split('-').collect();
    let mut key = Key::new(parts.pop()?);
    for part in parts {
        match part {
            "shift" => key.shift = true,
            "ctrl" => key.ctrl = true,
            "alt" => key.alt = true,
            _ => return None,
        }
    }
    key.is_known().then_some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_read_as_people_write_it() {
        assert_eq!(read_key("Enter"), Some(Key::new("enter")));
        let select_all = Key {
            ctrl: true,
            ..Key::new("a")
        };
        assert_eq!(read_key("Ctrl+A"), Some(select_all));
        assert_eq!(read_key("hyper-a"), None);
        assert_eq!(read_key("a"), None);
    }
}
