//! Lets an agent use a page. It names what it wants by the text that is on it, just as people do.

use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::spot::Spot;
use crate::web_apps::elements::{Gesture, Place, Pointed};
use crate::web_apps::keys::Key;
use crate::web_apps::live::{Input, LivePage, TIME_BETWEEN_TRIES};

/// Such as a list that is still opening.
const LONGEST_SEARCH: Duration = Duration::from_secs(3);

/// `on` is the text or the label of something on the page, that with its role before it, its id, or else a CSS selector.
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
    /// Key by key, in what has the focus, such as after a click on a field.
    Type(String),
    /// The same, but all at once.
    Paste(String),
    /// Such as `enter`, `ctrl-a` or `2`.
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

/// What `agent.js` found for the text of an agent.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Matches {
    count: usize,
    /// When there is more than one: what they are, each with an id. Not all when there are many.
    matches: Vec<String>,
    /// Null unless there is one.
    pointed: Option<Pointed>,
    /// Where the mouse can get to it. Null when something lies over it.
    spot: Option<Spot>,
    /// From the top left of the page.
    place: Option<Place>,
    is_disabled: bool,
    /// What lies over it.
    cover: Option<String>,
}

/// The one thing that has a name.
pub(super) struct Named {
    pointed: Pointed,
    spot: Option<Spot>,
    pub place: Place,
    is_disabled: bool,
    cover: Option<String>,
}

/// Why there is not one thing with a name.
pub(super) enum NotOne {
    Nothing,
    Several(Vec<String>, usize),
}

impl NotOne {
    pub fn describe(&self, name: &str) -> String {
        match self {
            Self::Nothing => format!("there is no \"{name}\" on the page"),
            Self::Several(matches, count) => {
                let shown = matches.join("\n");
                format!("there are {count} of \"{name}\", so use the id of the right one:\n{shown}")
            }
        }
    }
}

impl Named {
    /// Why it can't be clicked. The mouse goes through a disabled button on many pages, so that comes first.
    fn check_enabled(&self, name: &str) -> Result<(), String> {
        if self.is_disabled {
            return Err(format!("\"{name}\" is disabled"));
        }
        Ok(())
    }

    fn free_spot(&self, name: &str) -> Result<Spot, String> {
        self.spot.ok_or_else(|| match &self.cover {
            _ if self.is_disabled => format!("\"{name}\" is disabled"),
            Some(cover) => format!("this lies over \"{name}\": {cover}"),
            None => format!("the mouse can't get to \"{name}\""),
        })
    }
}

impl LivePage {
    /// Tells where the mouse is after it. The reason why it was not done is for the agent.
    pub fn act(&self, action: &Action) -> Result<Option<(Gesture, Spot)>, String> {
        let done = match action {
            Action::Click { on } => {
                let (target, spot) = self.search_named(on, |named| {
                    named.check_enabled(on)?;
                    Ok((named.pointed.target.clone(), named.free_spot(on)?))
                })?;
                self.lose(false);
                self.press_on(&target, spot, 1);
                self.follow(Gesture::Release(1), None);
                Some((Gesture::Press(1), spot))
            }
            Action::Hover { on } => {
                let spot = self.search_named(on, |named| named.free_spot(on))?;
                self.send(&Input::Move(spot, false));
                Some((Gesture::Move(false), spot))
            }
            Action::Choose { on, option } => {
                let target = self.search_named(on, |named| {
                    named.check_enabled(on)?;
                    Ok(named.pointed.target.clone())
                })?;
                if !self.choose(&target, option) {
                    return Err(format!("\"{on}\" has no choice \"{option}\""));
                }
                None
            }
            Action::Type(text) => {
                self.type_letters(text);
                None
            }
            Action::Paste(text) => {
                self.insert(text);
                None
            }
            Action::Press(written) => {
                match read_key(written)
                    .ok_or_else(|| format!("\"{written}\" is not a known key"))?
                {
                    Pressing::Letter(letter) => self.type_letters(&letter.to_string()),
                    Pressing::Key(key) => self.send(&Input::Key(key)),
                }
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
        Ok(done)
    }

    /// The page can still be opening it, or making it ready. `check` tells whether it is right, and why not.
    fn search_named<T>(
        &self,
        name: &str,
        check: impl Fn(&Named) -> Result<T, String>,
    ) -> Result<T, String> {
        let started = Instant::now();
        loop {
            let found = match self.find_named(name) {
                Ok(named) => check(&named),
                Err(reason) => Err(reason.describe(name)),
            };
            if found.is_ok() || started.elapsed() > LONGEST_SEARCH {
                return found;
            }
            thread::sleep(TIME_BETWEEN_TRIES);
        }
    }

    /// Brings it on screen.
    pub(super) fn find_named(&self, name: &str) -> Result<Named, NotOne> {
        let found: Option<Matches> = self.call_for_agent("findNamed", &[json!(name)]);
        let found = found.ok_or(NotOne::Nothing)?;
        match (found.pointed, found.place) {
            (Some(pointed), Some(place)) => Ok(Named {
                pointed,
                spot: found.spot,
                place,
                is_disabled: found.is_disabled,
                cover: found.cover,
            }),
            _ if found.count == 0 => Err(NotOne::Nothing),
            _ => Err(NotOne::Several(found.matches, found.count)),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Pressing {
    /// One that types something.
    Letter(char),
    Key(Key),
}

fn read_key(written: &str) -> Option<Pressing> {
    let mut letters = written.chars();
    if let (Some(letter), None) = (letters.next(), letters.next()) {
        return (!letter.is_control()).then_some(Pressing::Letter(letter));
    }
    let written = written.to_lowercase().replace('+', "-");
    if written == "space" {
        return Some(Pressing::Letter(' '));
    }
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
    key.is_known().then_some(Pressing::Key(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_read_as_people_write_it() {
        assert_eq!(read_key("Enter"), Some(Pressing::Key(Key::new("enter"))));
        let select_all = Key {
            ctrl: true,
            ..Key::new("a")
        };
        assert_eq!(read_key("Ctrl+A"), Some(Pressing::Key(select_all)));
        assert_eq!(read_key("hyper-a"), None);
        assert_eq!(read_key("A"), Some(Pressing::Letter('A')));
        assert_eq!(read_key("-"), Some(Pressing::Letter('-')));
        assert_eq!(read_key("Space"), Some(Pressing::Letter(' ')));
        assert_eq!(read_key(""), None);
        assert_eq!(read_key("nothing"), None);
    }
}
