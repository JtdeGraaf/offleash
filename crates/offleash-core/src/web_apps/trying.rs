//! Which browser is used. One that doesn't answer is skipped, for both versions, because two browsers draw a page
//! differently.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::running::RunningError;
use crate::running::programs::{find_all, find_first};
use crate::settings::WebSettings;
use crate::web_apps::connection::lock;
use crate::web_apps::live::{Listener, LiveEvent};

/// Another browser than the first one is used, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherBrowser {
    pub wanted: String,
    pub used: String,
    pub reason: String,
}

/// A browser that is on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundBrowser {
    pub name: String,
    /// How the settings write it.
    pub written: String,
}

/// To choose from, in the order of the settings.
pub fn find_browsers(web: &WebSettings) -> Vec<FoundBrowser> {
    let mut found: Vec<(PathBuf, FoundBrowser)> = Vec::new();
    for written in &web.browsers {
        let Some(program) = find_first(std::slice::from_ref(written)) else {
            continue;
        };
        if found.iter().all(|(known, _)| *known != program) {
            let file = name_of(&program);
            let known = web.browser_names.iter().find(|one| one.program == file);
            let browser = FoundBrowser {
                name: known.map_or(file, |one| one.name.clone()),
                written: written.clone(),
            };
            found.push((program, browser));
        }
    }
    found.into_iter().map(|(_, browser)| browser).collect()
}

#[derive(Default)]
pub struct Browsers {
    /// Those of the settings, in order. After a change in them, all get another try.
    asked: Vec<String>,
    /// They didn't answer, with why.
    silent: Vec<(PathBuf, String)>,
}

impl Browsers {
    /// The first one that didn't fail yet.
    pub fn choose(&mut self, web: &WebSettings) -> Result<PathBuf, RunningError> {
        let asked = web.browsers_in_order();
        if asked != self.asked {
            self.asked = asked;
            self.silent.clear();
        }
        let next = self.find_next();
        next.ok_or_else(|| RunningError::NotInstalled(self.asked.join(", ")))
    }

    fn find_next(&self) -> Option<PathBuf> {
        let is_silent = |program: &PathBuf| self.silent.iter().any(|(silent, _)| silent == program);
        let mut all = find_all(&self.asked).into_iter();
        all.find(|program| !is_silent(program))
    }

    /// Goes on with the next browser when one doesn't answer. When none does, it tells about the first one, and all get
    /// another try the next time.
    pub fn try_each<T>(
        &mut self,
        web: &WebSettings,
        mut work: impl FnMut(&Path) -> Result<T, RunningError>,
    ) -> Result<T, RunningError> {
        let mut first_error = None;
        let mut program = self.choose(web)?;
        loop {
            let (name, reason) = match work(&program) {
                Err(RunningError::NotUsable(name, reason)) => (name, reason),
                done => return done,
            };
            self.silent.push((program, reason.clone()));
            let first_error = first_error.get_or_insert((name, reason));
            match self.find_next() {
                Some(next) => program = next,
                None => {
                    self.silent.clear();
                    let (name, reason) = first_error.clone();
                    return Err(RunningError::NotUsable(name, reason));
                }
            }
        }
    }

    /// Null when the first browser works.
    pub fn used_instead(&self) -> Option<OtherBrowser> {
        let (wanted, reason) = self.silent.first()?;
        Some(OtherBrowser {
            wanted: name_of(wanted),
            used: name_of(&self.find_next()?),
            reason: reason.clone(),
        })
    }
}

/// What the user calls a browser.
pub fn name_of(program: &Path) -> String {
    let name = program.file_stem().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Listens to one browser after another. Only the one that stays may tell that it stopped.
#[derive(Clone)]
pub struct Tries(Arc<Mutex<Listener>>);

/// One of them.
#[derive(Clone, Default)]
pub struct Try(Arc<Mutex<TryState>>);

#[derive(Default)]
struct TryState {
    stays: bool,
    has_ended: bool,
}

impl Tries {
    pub fn new(listen: Listener) -> Self {
        Self(Arc::new(Mutex::new(listen)))
    }

    pub fn listen(&self, one: &Try) -> Listener {
        let (listen, one) = (self.0.clone(), one.clone());
        Box::new(move |event| {
            if matches!(event, LiveEvent::Ended) {
                let mut state = lock(&one.0);
                state.has_ended = true;
                if !state.stays {
                    return;
                }
            }
            lock(&listen)(event);
        })
    }

    pub fn keep(&self, one: &Try) {
        let mut state = lock(&one.0);
        state.stays = true;
        if state.has_ended {
            drop(state);
            lock(&self.0)(LiveEvent::Ended);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use crate::settings::SettingsFile;

    use super::*;

    fn settings_with(browsers: &[&str]) -> WebSettings {
        let settings = SettingsFile::in_folder(Path::new("")).read_or_defaults();
        let mut web = settings.rendering.web;
        web.browsers = browsers.iter().map(ToString::to_string).collect();
        web
    }

    fn fail(program: &Path) -> RunningError {
        RunningError::NotUsable(name_of(program), "silent".to_owned())
    }

    #[test]
    fn the_next_browser_is_used_when_one_does_not_answer() {
        // Any program will do.
        let web = settings_with(&["git", "not-on-this-pc", "cargo"]);
        let mut browsers = Browsers::default();
        let mut tried = Vec::new();
        let mut look = |browsers: &mut Browsers, web: &WebSettings| {
            let used = browsers.try_each(web, |program| {
                let name = name_of(program);
                tried.push(name.clone());
                if name == "git" {
                    Err(fail(program))
                } else {
                    Ok(name)
                }
            });
            used.unwrap()
        };

        assert_eq!(look(&mut browsers, &web), "cargo");
        assert_eq!(look(&mut browsers, &web), "cargo");
        let instead = browsers.used_instead().unwrap();
        assert_eq!(
            (&*instead.wanted, &*instead.used, &*instead.reason),
            ("git", "cargo", "silent")
        );

        look(&mut browsers, &settings_with(&["cargo", "git"]));
        assert_eq!(browsers.used_instead(), None);
        assert_eq!(tried, ["git", "cargo", "cargo", "cargo"]);
    }

    #[test]
    fn all_browsers_get_another_try_after_none_answered() {
        let web = settings_with(&["git", "cargo"]);
        let mut browsers = Browsers::default();
        for _ in 0..2 {
            let mut tried = 0;
            let answer = browsers.try_each(&web, |program| {
                tried += 1;
                Err::<(), _>(fail(program))
            });
            assert!(matches!(answer, Err(RunningError::NotUsable(name, _)) if name == "git"));
            assert_eq!(tried, 2);
        }
    }

    #[test]
    fn only_the_browser_that_stays_can_end() {
        let (sender, events) = mpsc::channel();
        let tries = Tries::new(Box::new(move |event| sender.send(event).unwrap()));
        let (first, second) = (Try::default(), Try::default());

        tries.listen(&first)(LiveEvent::Ended);
        let mut listen = tries.listen(&second);
        tries.keep(&second);
        assert!(events.try_recv().is_err());
        listen(LiveEvent::Ended);
        assert!(matches!(events.try_recv(), Ok(LiveEvent::Ended)));

        let third = Try::default();
        tries.listen(&third)(LiveEvent::Ended);
        tries.keep(&third);
        assert!(matches!(events.try_recv(), Ok(LiveEvent::Ended)));
    }
}
