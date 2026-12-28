//! Starts a browser that nobody sees, and finds out why when it doesn't answer.

use std::fmt::Display;
use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::running::RunningError;
use crate::running::progress::Working;
use crate::web_apps::connection::{Connection, Event, Running};
use crate::web_apps::live::TIME_BETWEEN_TRIES;

/// A browser that is ready to start.
pub struct Start {
    /// What the user calls it.
    pub name: String,
    pub command: Command,
    /// Where it writes what it says. It starts empty each time.
    pub log: PathBuf,
    /// Until it has a page. Another browser is used after that.
    pub longest_start: Duration,
    /// For everything it is asked later.
    pub longest_answer: Duration,
    /// The user can stop it.
    pub working: Working,
}

pub struct Started {
    pub name: String,
    pub log: PathBuf,
    pub browser: Connection,
    /// How the browser calls its first page.
    pub session: String,
    pub running: Running,
}

/// Only while it starts. After that, who listens hears that it stopped.
struct Starting<'a> {
    browser: &'a Connection,
    first: Child,
    until: Instant,
    working: &'a Working,
}

/// Another browser is used then.
pub fn no_browser(name: &str, reason: &dyn Display, log: &Path) -> RunningError {
    RunningError::NoBrowser(name.to_owned(), format!("{reason} ({})", log.display()))
}

impl Start {
    /// `listen` is as in `Connection::new`.
    pub fn open(
        self,
        listen: impl FnMut(&Connection, Option<Event>) + Send + 'static,
    ) -> Result<Started, RunningError> {
        self.working.check()?;
        let not_used = |reason: &dyn Display| no_browser(&self.name, reason, &self.log);
        let opened = open_log(&self.log).and_then(|log| {
            let started =
                Connection::start(self.command, log.try_clone()?, self.longest_answer, listen);
            Ok((log, started?))
        });
        let (mut log, (browser, running, first)) = opened.map_err(|error| not_used(&error))?;
        let mut starting = Starting {
            browser: &browser,
            until: Instant::now() + self.longest_start,
            first,
            working: &self.working,
        };
        let found = starting.find_page();
        self.working.check()?;
        let session = found.map_err(|reason| {
            let reason = format!("{reason}, {}", starting.describe());
            // The reason is told anyway.
            let _ = writeln!(log, "Offleash: {reason}");
            not_used(&reason)
        })?;
        Ok(Started {
            name: self.name,
            log: self.log,
            browser,
            session,
            running,
        })
    }
}

impl Starting<'_> {
    /// The browser needs a moment before it has a page.
    fn find_page(&mut self) -> Result<String, String> {
        // The first one it tells about is the page itself.
        self.ask("Target.setDiscoverTargets", json!({ "discover": true }))?;
        loop {
            let found = self.ask("Target.getTargets", json!({}))?;
            let mut targets = found["targetInfos"].as_array().into_iter().flatten();
            if let Some(page) = targets.find(|target| target["type"] == "page") {
                let page = json!({ "targetId": page["targetId"], "flatten": true });
                let attached = self.ask("Target.attachToTarget", page)?;
                let session = attached["sessionId"].as_str();
                return session
                    .map(str::to_owned)
                    .ok_or_else(|| "it has no page".to_owned());
            }
            if self.is_over() {
                return Err("it opened no page".to_owned());
            }
            thread::sleep(TIME_BETWEEN_TRIES);
        }
    }

    /// Another program can still have the pipe of a browser that stopped, so the pipe alone doesn't tell.
    fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let answer = self.browser.ask_ahead(None, method, params)?;
        loop {
            if let Ok(answer) = answer.recv_timeout(TIME_BETWEEN_TRIES) {
                return answer;
            }
            if !matches!(self.first.try_wait(), Ok(None)) || self.is_over() {
                return Err(format!("no answer to {method}"));
            }
        }
    }

    fn is_over(&self) -> bool {
        self.working.is_cancelled() || Instant::now() > self.until
    }

    fn describe(&mut self) -> String {
        let process = self.first.id();
        match self.first.try_wait() {
            Ok(Some(status)) => format!("process {process} stopped by itself with {status}"),
            Ok(None) => format!("process {process} still runs"),
            Err(error) => format!("process {process} can't be found: {error}"),
        }
    }
}

/// Both the browser and Offleash write at its end.
fn open_log(path: &Path) -> io::Result<File> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    File::create(path)?;
    File::options().append(true).open(path)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::program::hidden_command;

    use super::*;

    #[test]
    fn a_browser_that_stops_is_not_waited_for() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("browser.log");
        // It knows none of the arguments of a browser.
        let start = Start {
            name: "git".to_owned(),
            command: hidden_command("git"),
            log: log.clone(),
            longest_start: Duration::from_secs(60),
            longest_answer: Duration::from_secs(60),
            working: Working::default(),
        };
        let started = Instant::now();

        let Err(RunningError::NoBrowser(name, reason)) = start.open(|_, _| ()) else {
            panic!("git is no browser");
        };

        assert!(started.elapsed() < Duration::from_secs(30));
        assert_eq!(name, "git");
        assert!(reason.contains("stopped by itself"), "{reason}");
        let said = fs::read_to_string(log).unwrap();
        assert!(said.contains("unknown option"), "{said}");
        assert!(said.contains("Offleash: "), "{said}");
    }

    #[test]
    fn a_browser_that_says_nothing_can_be_stopped() {
        let folder = tempfile::tempdir().unwrap();
        // It waits for more, just as a browser that hangs.
        let mut command = hidden_command("git");
        command.args(["-c", "alias.wait=!sleep 60 #", "wait"]);
        let working = Working::default();
        let start = Start {
            name: "git".to_owned(),
            command,
            log: folder.path().join("browser.log"),
            longest_start: Duration::from_secs(60),
            longest_answer: Duration::from_secs(60),
            working: working.clone(),
        };
        let started = Instant::now();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            working.cancel();
        });

        assert!(matches!(
            start.open(|_, _| ()),
            Err(RunningError::Cancelled)
        ));
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}
