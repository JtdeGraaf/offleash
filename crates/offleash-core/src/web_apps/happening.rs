//! What happens in a browser page: what it is loading, and which errors are of the app itself.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::web_apps::connection::{Event, lock};

/// Some apps keep a request open to hear of news.
const LONGEST_REQUEST: Duration = Duration::from_secs(10);
/// These stay open, or nobody waits for them.
const NOT_WAITED_FOR: [&str; 4] = ["EventSource", "WebSocket", "Ping", "Media"];

/// Shared by who listens to the browser and who uses the page.
#[derive(Clone, Default)]
pub struct Happening(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    requests: HashMap<String, Instant>,
    /// The page waits until the user answers.
    asks_user: bool,
    has_ended: bool,
}

impl Happening {
    pub fn asks_user(&self) -> bool {
        lock(&self.0).asks_user
    }

    pub fn has_ended(&self) -> bool {
        lock(&self.0).has_ended
    }

    pub fn is_fetching(&self) -> bool {
        let state = lock(&self.0);
        let mut started = state.requests.values();
        started.any(|started| started.elapsed() < LONGEST_REQUEST)
    }

    pub fn take_over(&self, change: Change) {
        let mut state = lock(&self.0);
        match change {
            Change::Asks(request) => {
                state.requests.insert(request, Instant::now());
            }
            Change::GotAnswer(request) => {
                state.requests.remove(&request);
            }
            Change::AsksUser(asks_user) => state.asks_user = asks_user,
            Change::Ended => state.has_ended = true,
        }
    }
}

pub enum Change {
    /// The page asks a server for something.
    Asks(String),
    GotAnswer(String),
    AsksUser(bool),
    Ended,
}

impl Change {
    /// `event` is null after the last one.
    pub fn of(event: Option<&Event>) -> Option<Self> {
        let Some(Event { method, params, .. }) = event else {
            return Some(Self::Ended);
        };
        let request = || params["requestId"].as_str().unwrap_or_default().to_owned();
        let kind = params["type"].as_str().unwrap_or_default();
        match method.as_str() {
            "Network.requestWillBeSent" if !NOT_WAITED_FOR.contains(&kind) => {
                Some(Self::Asks(request()))
            }
            "Network.loadingFinished" | "Network.loadingFailed" => Some(Self::GotAnswer(request())),
            "Page.javascriptDialogOpening" if kind != "beforeunload" => Some(Self::AsksUser(true)),
            "Page.javascriptDialogClosed" => Some(Self::AsksUser(false)),
            _ => None,
        }
    }
}

/// Browsers also run scripts of their own and of extensions in a page. Their errors say nothing about the app.
#[derive(Default)]
pub struct Errors {
    /// How the browser calls the places where such scripts run.
    of_others: HashSet<u64>,
}

impl Errors {
    /// Gives back an error that the app did not handle.
    pub fn take_over(&mut self, event: &Event) -> Option<String> {
        let params = &event.params;
        match event.method.as_str() {
            "Runtime.executionContextCreated" => {
                let context = &params["context"];
                let is_of_page = context["auxData"]["isDefault"].as_bool().unwrap_or(true);
                if let Some(id) = context["id"].as_u64()
                    && (!is_of_page || is_of_extension(&context["origin"]))
                {
                    self.of_others.insert(id);
                }
            }
            "Runtime.executionContextsCleared" => self.of_others.clear(),
            "Runtime.exceptionThrown" => {
                let about = &params["exceptionDetails"];
                let place = about["executionContextId"].as_u64();
                let is_elsewhere = place.is_some_and(|id| self.of_others.contains(&id));
                let script = &about["stackTrace"]["callFrames"][0]["url"];
                let is_of_others =
                    is_elsewhere || is_of_extension(script) || is_of_extension(&about["url"]);
                return (!is_of_others).then(|| read_error(about));
            }
            _ => {}
        }
        None
    }
}

/// Such as `chrome-extension://…`, and browsers call it differently.
fn is_of_extension(address: &Value) -> bool {
    let scheme = address.as_str().and_then(|address| address.split_once(':'));
    scheme.is_some_and(|(scheme, _)| scheme.ends_with("-extension"))
}

/// `about` is what the browser tells about an error that the page did not handle.
fn read_error(about: &Value) -> String {
    let said = about["exception"]["description"].as_str();
    let said = said.or_else(|| about["exception"]["value"].as_str());
    let said = said.or_else(|| about["text"].as_str());
    // The lines below it tell where in the code it was.
    let first = said.and_then(|said| said.lines().next());
    first.unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn event(method: &str, params: Value) -> Event {
        Event {
            session: String::new(),
            method: method.to_owned(),
            params,
        }
    }

    #[test]
    fn an_error_of_an_extension_is_not_one_of_the_app() {
        let mut errors = Errors::default();
        let context = |id: u64, origin: &str, is_default: bool| {
            let context =
                json!({ "id": id, "origin": origin, "auxData": { "isDefault": is_default } });
            event(
                "Runtime.executionContextCreated",
                json!({ "context": context }),
            )
        };
        errors.take_over(&context(1, "http://localhost:5173", true));
        errors.take_over(&context(2, "chrome-extension://abc", false));
        let mut thrown = |id: u64, script: &str| {
            let about = json!({
                "executionContextId": id, "text": "Uncaught (in promise)",
                "exception": { "description": "Error: No price\n    at app.js" },
                "stackTrace": { "callFrames": [{ "url": script }] },
            });
            errors.take_over(&event(
                "Runtime.exceptionThrown",
                json!({ "exceptionDetails": about }),
            ))
        };

        let own = thrown(1, "http://localhost:5173/app.js");
        assert_eq!(own.as_deref(), Some("Error: No price"));
        assert_eq!(thrown(2, ""), None);
        // It can also put a script in the page itself.
        assert_eq!(thrown(1, "chrome-extension://abc/inject.js"), None);
    }

    #[test]
    fn a_page_is_busy_until_its_requests_are_answered() {
        let happening = Happening::default();
        let request =
            |id: &str, kind: &str| json!({ "requestId": id, "type": kind, "request": {} });
        let tell = |method: &str, params: Value| {
            if let Some(change) = Change::of(Some(&event(method, params))) {
                happening.take_over(change);
            }
        };

        tell("Network.requestWillBeSent", request("1", "EventSource"));
        assert!(!happening.is_fetching());
        tell("Network.requestWillBeSent", request("2", "Fetch"));
        assert!(happening.is_fetching());
        tell("Network.loadingFinished", request("2", ""));
        assert!(!happening.is_fetching());
    }
}
