//! Talks to a browser that nobody sees, over a pipe that no other program can use.
//!
//! The messages are those of the Chrome DevTools Protocol: JSON, with a zero after each one.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::platform::{Family, start_with_pipes};
use crate::running::progress::Working;

/// For something that needs no work.
const LONGEST_EASY_ANSWER: Duration = Duration::from_secs(3);
const TIME_BETWEEN_LOOKS: Duration = Duration::from_millis(50);

pub type Answer = Result<Value, String>;

/// Something that happened in the browser.
pub struct Event {
    /// The page it is about. Empty for the browser itself.
    pub session: String,
    pub method: String,
    pub params: Value,
}

/// Can be used from more than one thread.
#[derive(Clone)]
pub struct Connection {
    shared: Arc<Shared>,
}

struct Shared {
    /// A server can take a while to make a page, and the browser only answers after that.
    longest_answer: Duration,
    writer: Mutex<Box<dyn Write + Send>>,
    waiting: Mutex<Waiting>,
}

#[derive(Default)]
struct Waiting {
    last_id: u64,
    /// Nobody answers any more after the browser stopped.
    has_ended: bool,
    answers: HashMap<u64, Sender<Answer>>,
}

/// The browser stops when one of these is gone, so both the page and the app it shows can stop it.
#[derive(Clone)]
pub struct Running {
    family: Arc<Mutex<Option<Family>>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        lock(&self.family).take();
    }
}

impl Connection {
    /// Starts a browser without a window. `log` gets what it says. `listen` is as in `new`.
    pub fn start(
        command: Command,
        log: File,
        longest_answer: Duration,
        listen: impl FnMut(&Self, Option<Event>) + Send + 'static,
    ) -> io::Result<(Self, Running, Child)> {
        let (first, family, reader, writer) = start_with_pipes(command, log)?;
        let running = Running {
            family: Arc::new(Mutex::new(Some(family))),
        };
        let connection = Self::new(reader, writer, longest_answer, listen);
        Ok((connection, running, first))
    }

    /// `listen` is called on a thread of its own, one event at a time. It gets null after the last one.
    fn new(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        longest_answer: Duration,
        mut listen: impl FnMut(&Self, Option<Event>) + Send + 'static,
    ) -> Self {
        let connection = Self {
            shared: Arc::new(Shared {
                longest_answer,
                writer: Mutex::new(Box::new(writer)),
                waiting: Mutex::default(),
            }),
        };
        let listening = connection.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(reader);
            while let Some(message) = read_message(&mut reader) {
                if let Some(event) = listening.take(message) {
                    listen(&listening, Some(event));
                }
            }
            let mut waiting = lock(&listening.shared.waiting);
            waiting.has_ended = true;
            waiting.answers.clear();
            drop(waiting);
            listen(&listening, None);
        });
        connection
    }

    /// Waits for the answer. `session` is the page it is for, or null for the browser itself.
    pub fn ask(&self, session: Option<&str>, method: &str, params: Value) -> Answer {
        let answer = self.ask_ahead(session, method, params)?;
        answer
            .recv_timeout(self.shared.longest_answer)
            .unwrap_or_else(|_| Err(no_answer(method)))
    }

    /// The same, but not longer than this, and only until the user doesn't want it any more.
    pub fn ask_while_wanted(
        &self,
        session: &str,
        method: &str,
        params: Value,
        longest: Duration,
        working: &Working,
    ) -> Answer {
        let answer = self.ask_ahead(Some(session), method, params)?;
        let until = Instant::now() + longest;
        loop {
            match answer.recv_timeout(TIME_BETWEEN_LOOKS) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Timeout)
                    if !working.is_cancelled() && Instant::now() < until => {}
                Err(_) => return Err(no_answer(method)),
            }
        }
    }

    /// The same as `ask`, but it stops waiting as soon as nobody can answer.
    pub fn ask_unless(
        &self,
        session: &str,
        method: &str,
        params: Value,
        is_hopeless: impl Fn() -> bool,
    ) -> Answer {
        let answer = self.ask_ahead(Some(session), method, params)?;
        let until = Instant::now() + self.shared.longest_answer;
        loop {
            match answer.recv_timeout(TIME_BETWEEN_LOOKS) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Timeout) if !is_hopeless() && Instant::now() < until => {}
                Err(_) => return Err(no_answer(method)),
            }
        }
    }

    /// Whether the browser itself is the problem, instead of a server that takes long. A page that waits for its server
    /// answers nothing either, so this doesn't ask the page.
    pub fn is_silent(&self) -> bool {
        let asked = self.ask_ahead(None, "Browser.getVersion", json!({}));
        asked.is_err()
            || asked.is_ok_and(|answer| answer.recv_timeout(LONGEST_EASY_ANSWER).is_err())
    }

    /// For when something else has to happen before the answer comes.
    pub fn ask_ahead(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Receiver<Answer>, String> {
        let (sender, answer) = mpsc::channel();
        self.send(session, method, params, Some(sender))
            .map_err(|error| error.to_string())?;
        Ok(answer)
    }

    /// Doesn't wait, so nobody hears when it went wrong.
    /// `session` is empty for the browser itself.
    pub fn tell(&self, session: &str, method: &str, params: Value) {
        // Someone who listens hears that the browser stopped.
        let session = Some(session).filter(|session| !session.is_empty());
        let _ = self.send(session, method, params, None);
    }

    fn send(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
        answer: Option<Sender<Answer>>,
    ) -> io::Result<()> {
        let mut waiting = lock(&self.shared.waiting);
        if waiting.has_ended {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        waiting.last_id += 1;
        let id = waiting.last_id;
        if let Some(answer) = answer {
            waiting.answers.insert(id, answer);
        }
        drop(waiting);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = session.into();
        }
        let mut writer = lock(&self.shared.writer);
        writer.write_all(format!("{message}\0").as_bytes())?;
        writer.flush()
    }

    /// Passes an answer on to who waits for it, and gives an event back.
    fn take(&self, mut message: Value) -> Option<Event> {
        let Some(id) = message["id"].as_u64() else {
            return Some(Event {
                session: message["sessionId"].as_str().unwrap_or_default().to_owned(),
                method: message["method"].as_str()?.to_owned(),
                params: message["params"].take(),
            });
        };
        let waits = lock(&self.shared.waiting).answers.remove(&id)?;
        let answer = match message["error"]["message"].as_str() {
            Some(reason) => Err(reason.to_owned()),
            None => Ok(message["result"].take()),
        };
        // It can have waited too long already.
        let _ = waits.send(answer);
        None
    }
}

fn no_answer(method: &str) -> String {
    format!("no answer to {method}")
}

/// Null when the browser stopped.
fn read_message(reader: &mut impl io::BufRead) -> Option<Value> {
    let mut message = Vec::new();
    reader.read_until(0, &mut message).ok()?;
    message.pop_if(|last| *last == 0)?;
    serde_json::from_slice(&message).ok()
}

/// What is inside stays right, also when another thread stopped halfway.
pub fn lock<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONGEST_ANSWER: Duration = Duration::from_secs(15);

    /// Answers every question with its method, after an event that tells for which page it was.
    fn start_browser(listen: impl FnMut(Option<Event>) + Send + 'static) -> Connection {
        let (questions, writer) = io::pipe().unwrap();
        let (reader, mut answers) = io::pipe().unwrap();
        thread::spawn(move || {
            let mut questions = BufReader::new(questions);
            while let Some(question) = read_message(&mut questions) {
                let event = json!({ "method": "asked", "params": question["sessionId"] });
                let answer = match question["method"].as_str().unwrap() {
                    "stop" => return,
                    "hang" => {
                        // It still reads, but says nothing any more.
                        while read_message(&mut questions).is_some() {}
                        return;
                    }
                    "wrong" => {
                        json!({ "id": question["id"], "error": { "message": "no such thing" } })
                    }
                    method => json!({ "id": question["id"], "result": method }),
                };
                write!(answers, "{event}\0{answer}\0").unwrap();
            }
        });
        let mut listen = listen;
        Connection::new(reader, writer, LONGEST_ANSWER, move |_, event| {
            listen(event);
        })
    }

    #[test]
    fn answers_go_to_who_asked_and_events_to_who_listens() {
        let (sender, heard) = mpsc::channel();
        let browser = start_browser(move |event| {
            let _ = sender.send(event.map(|event| (event.method, event.params)));
        });

        assert_eq!(browser.ask(None, "first", json!({})), Ok("first".into()));
        browser.tell("page", "second", json!({}));
        let answer = browser.ask(Some("page"), "wrong", json!({}));
        assert_eq!(answer, Err("no such thing".to_owned()));

        let heard: Vec<_> = heard.iter().take(3).flatten().collect();
        let asked = |page: Value| ("asked".to_owned(), page);
        assert_eq!(
            heard,
            [
                asked(Value::Null),
                asked("page".into()),
                asked("page".into())
            ]
        );
    }

    #[test]
    fn a_browser_that_hangs_is_told_apart_from_one_that_waits() {
        let browser = start_browser(|_| ());
        assert!(!browser.is_silent());

        browser.tell("page", "hang", json!({}));
        assert!(browser.is_silent());

        let (working, started) = (Working::default(), Instant::now());
        working.cancel();
        let answer = browser.ask_while_wanted("page", "first", json!({}), LONGEST_ANSWER, &working);
        assert_eq!(answer, Err("no answer to first".to_owned()));
        assert!(started.elapsed() < LONGEST_ANSWER);
    }

    #[test]
    fn nobody_waits_for_a_browser_that_stopped() {
        let (sender, heard) = mpsc::channel();
        let browser = start_browser(move |event| {
            let _ = sender.send(event.is_none());
        });

        assert!(browser.ask(None, "stop", json!({})).is_err());
        assert_eq!(heard.recv(), Ok(true));
        assert!(browser.ask(None, "first", json!({})).is_err());
    }
}
