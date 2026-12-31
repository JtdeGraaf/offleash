//! Lets an agent read a page when it is ready, or wait for something on it.

use std::thread;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::web_apps::elements::script_for_agent;
use crate::web_apps::live::{LivePage, TIME_BETWEEN_TRIES};

/// Some fields wait a moment after the last key before they search.
const QUIET_TIME: Duration = Duration::from_millis(500);
/// Without a wish of the agent. A page can also move all the time.
const LONGEST_SETTLING: Duration = Duration::from_secs(5);
const LONGEST_LOADING: Duration = Duration::from_secs(10);

/// What an agent wants to know of a page.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Looking {
    /// A CSS selector for the part to read. Null for the page, or for what lies over it.
    pub within: Option<String>,
    /// What can be clicked, instead of the text.
    pub lists_elements: bool,
    /// Null to give the page only a moment.
    pub wait_for: Option<Waiting>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Waiting {
    pub until: Until,
    pub longest_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Until {
    /// This text is on the page.
    Shows(String),
    /// This text is not on the page any more.
    IsGone(String),
    /// Nothing changes, and nothing is loading.
    IsQuiet,
}

/// Why the page may not be as the agent wanted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotReady {
    /// It did not happen in this many seconds.
    Waited(Until, u64),
    StillLoading,
}

/// What `agent.js` read.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Read {
    pub text: String,
    /// The page does not have the part.
    pub is_missing: bool,
    /// Only what lies over the page was read, such as a dialog.
    pub hides_page: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Looked {
    pub read: Read,
    pub not_ready: Option<NotReady>,
}

impl LivePage {
    /// Null while the page waits for an answer of the user, because nothing can be read then.
    pub fn look(&self, looking: &Looking) -> Option<Looked> {
        let not_ready = self.wait(looking.wait_for.as_ref());
        let function = if looking.lists_elements {
            "list"
        } else {
            "read"
        };
        let read = self.call_for_agent(function, &[json!(looking.within)]);
        if self.asks_user() {
            return None;
        }
        Some(Looked {
            read: read.unwrap_or_default(),
            not_ready,
        })
    }

    fn wait(&self, waiting: Option<&Waiting>) -> Option<NotReady> {
        let Some(Waiting {
            until,
            longest_seconds,
        }) = waiting
        else {
            return self.settle();
        };
        let longest = Duration::from_secs(*longest_seconds);
        let has = |text: &str| self.call_for_agent::<bool>("hasText", &[json!(text)]);
        let is_done = match until {
            Until::Shows(text) => self.wait_until(longest, || has(text) == Some(true)),
            Until::IsGone(text) => {
                // It can still have to come first, such as "Loading".
                self.settle();
                self.wait_until(longest, || has(text) == Some(false))
            }
            Until::IsQuiet => self.wait_until_quiet(longest),
        };
        if !is_done {
            return Some(NotReady::Waited(until.clone(), *longest_seconds));
        }
        match until {
            Until::IsQuiet => None,
            _ => self.settle(),
        }
    }

    /// For a moment. Something that never stops moving is no problem.
    fn settle(&self) -> Option<NotReady> {
        let is_quiet = self.wait_until_quiet(LONGEST_SETTLING);
        let is_loading = || self.mark().is_none() || self.is_fetching();
        if is_quiet || !is_loading() {
            return None;
        }
        let is_loaded =
            self.wait_until(LONGEST_LOADING - LONGEST_SETTLING, || self.mark().is_some());
        let is_ready = is_loaded && !self.is_fetching();
        (!is_ready).then_some(NotReady::StillLoading)
    }

    fn wait_until_quiet(&self, longest: Duration) -> bool {
        let mut last = None;
        let mut since = Instant::now();
        self.wait_until(longest, || {
            let mark = self.mark();
            if mark != last || self.is_fetching() {
                last = mark;
                since = Instant::now();
            }
            last.is_some() && since.elapsed() >= QUIET_TIME
        })
    }

    fn mark(&self) -> Option<String> {
        self.call_for_agent("mark", &[])
    }

    /// Stops when the page asks the user something, because it does nothing until the answer.
    fn wait_until(&self, longest: Duration, mut is_so: impl FnMut() -> bool) -> bool {
        let until = Instant::now() + longest;
        loop {
            if is_so() {
                return true;
            }
            if self.asks_user() || self.has_ended() || Instant::now() >= until {
                return false;
            }
            thread::sleep(TIME_BETWEEN_TRIES);
        }
    }

    /// Null when the page has no answer, such as while it goes to another one or asks the user something.
    pub(super) fn call_for_agent<T: DeserializeOwned>(
        &self,
        function: &str,
        arguments: &[Value],
    ) -> Option<T> {
        let script = script_for_agent(function, arguments);
        let asked = json!({ "expression": script, "returnByValue": true });
        let mut answer = self.ask_unless_asked("Runtime.evaluate", asked)?;
        serde_json::from_value(answer["result"]["value"].take()).ok()
    }
}
