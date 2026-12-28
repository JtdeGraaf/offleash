//! Pages of a web app, before and now. Both versions run from a copy, and share the backend that the settings name.
//!
//! The browser finds both at the address the app normally has, because a sign-in and a backend often only accept that one.

mod browser;
mod compare;
mod connection;
pub mod elements;
pub mod keys;
pub mod live;
mod pictures;
pub mod shots;
mod starting;
mod trying;
mod version;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::comments::Side;
use crate::git::GitError;
use crate::previews::Rendered;
use crate::running::RunningError;
use crate::running::failed;
use crate::settings::{Limits, WebApp, WebSettings};
use crate::trust::{Trust, find_missing_trust, find_repository, is_at};
use crate::version::Compared;
use crate::web_apps::browser::Browser;
use crate::web_apps::compare::find_change;
use crate::web_apps::live::{Listener, LivePage};
use crate::web_apps::pictures::PageOnPicture;
pub use crate::web_apps::pictures::PageProblem;
use crate::web_apps::trying::{Browsers, Tries, Try};
pub use crate::web_apps::trying::{FoundBrowser, OtherBrowser, find_browsers};
use crate::web_apps::version::{Asked, RunningVersion};

const FOLDER: &str = "web";

pub enum PagesAnswer {
    Rendered(Vec<RenderedPage>),
    /// Nothing was started, because the user has to decide first.
    NeedsTrust(Trust),
}

pub struct RenderedPage {
    /// As in the settings, such as `/settings`.
    pub page: String,
    /// The part with the first change, or the top when nothing changed.
    pub rendered: Rendered,
    /// How far down that part starts, in pixels.
    pub top: usize,
    pub problems: Sides<Option<PageProblem>>,
}

/// Something for each of the two versions.
pub struct Sides<T> {
    pub before: T,
    pub now: T,
}

/// What to open for the user to use.
pub struct AskedPage {
    /// As in the settings, such as `/settings`.
    pub page: String,
    /// How many pixels of the screen there are for each of the page.
    pub sharpness: f32,
}

pub enum LiveAnswer {
    /// Null for a version that has no such app.
    Opened(Sides<Option<LivePage>>),
    /// Nothing was started, because the user has to decide first.
    NeedsTrust(Trust),
}

impl WebApp {
    /// Whether a page can look different because of this file. The folder of the app can be empty.
    pub fn has_page_code(&self, path: &str, settings: &WebSettings) -> bool {
        Path::new(path).starts_with(&self.folder) && settings.page_code.is_match(path)
    }

    /// `page` is as in the settings, such as `/settings`.
    pub fn address_of(&self, page: &str) -> String {
        let page = page.trim_start_matches('/');
        format!("{}/{page}", self.address.trim_end_matches('/'))
    }

    /// The other way around. An address outside of the app, such as where the user signs in, stays whole.
    pub fn page_at<'a>(&self, address: &'a str) -> &'a str {
        let page = address.strip_prefix(self.address.trim_end_matches('/'));
        page.filter(|page| page.starts_with('/')).unwrap_or(address)
    }
}

impl PageProblem {
    /// With a page of the app as in the settings.
    fn with_page_of(self, app: &WebApp) -> Self {
        match self {
            Self::WentTo(address) => Self::WentTo(app.page_at(&address).to_owned()),
            other => other,
        }
    }
}

/// The app of this repository, when the user set one up.
pub fn find_web_app(root: &Path, settings: &WebSettings) -> Result<Option<WebApp>, GitError> {
    let repository = find_repository(root)?;
    let mut apps = settings.apps.iter();
    Ok(apps
        .find(|app| is_at(&app.repository, &repository))
        .cloned())
}

/// Tells the reviews apart that can use an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsedBy(pub u64);

/// The app of a review, and what the user said about it.
#[derive(Clone, Copy)]
pub struct AppInReview<'a> {
    pub code: Compared<'a>,
    pub app: &'a WebApp,
    pub used_by: UsedBy,
    pub settings: &'a WebSettings,
    pub limits: Limits,
    /// What the user said yes to for this review.
    pub allowed: Option<Trust>,
}

impl<'a> AppInReview<'a> {
    fn asked(&self) -> Asked<'a> {
        Asked {
            root: self.code.root,
            app: self.app,
            web: self.settings,
            limits: self.limits,
        }
    }
}

/// The apps that run now. Each one runs for one review at a time, because its packages are only installed once for all
/// worktrees of a repository. The next review that asks for it takes it over.
pub struct WebApps {
    data_folder: PathBuf,
    running: HashMap<PathBuf, RunningApp>,
    browsers: Browsers,
}

struct RunningApp {
    used_by: UsedBy,
    versions: BothVersions,
}

type BothVersions = Sides<RunningVersion>;

impl BothVersions {
    /// Runs the app in both, except in one that has no such app.
    fn follow(&mut self, asked: Asked, code: Compared) -> Result<(), RunningError> {
        let start = code.find_before()?;
        let (before, now) = rayon::join(
            || self.before.follow(start.as_ref(), asked),
            || self.now.follow(Some(code.version), asked),
        );
        before.and(now)
    }
}

impl WebApps {
    pub fn new(data_folder: PathBuf) -> Self {
        Self {
            data_folder,
            running: HashMap::new(),
            browsers: Browsers::default(),
        }
    }

    pub fn render(&mut self, review: AppInReview) -> Result<PagesAnswer, RunningError> {
        if let Some(trust) = find_missing_trust(review.code, &self.data_folder, review.allowed)? {
            return Ok(PagesAnswer::NeedsTrust(trust));
        }
        let asked = review.asked();
        let folder = self.folder_of(review.app);
        let running = take_over(&mut self.running, &folder, review.used_by);
        running.follow(asked, review.code)?;

        let (before, now) = self.browsers.try_each(review.settings, |program| {
            let browser = Browser {
                program: program.to_owned(),
                folder: folder.clone(),
                asked,
            };
            let pictures_of = |version: &RunningVersion, name| {
                let server = version.server.as_ref();
                let pictures = server.map(|server| browser.make_pictures(server, name));
                Ok::<_, RunningError>(pictures.transpose()?.unwrap_or_default())
            };
            let (before, now) = rayon::join(
                || pictures_of(&running.before, "before"),
                || pictures_of(&running.now, "now"),
            );
            Ok((before?, now?))
        })?;
        let (mut before, mut now) = (before.into_iter(), now.into_iter());
        let mut pages = Vec::new();
        for page in &review.app.pages {
            let (before, now) = (before.next(), now.next());
            let problem_of = |made: &Option<PageOnPicture>| made.as_ref()?.problem.clone();
            let problems = Sides {
                before: problem_of(&before).map(|one| one.with_page_of(review.app)),
                now: problem_of(&now).map(|one| one.with_page_of(review.app)),
            };
            let picture_of = |made: Option<PageOnPicture>| made?.picture;
            let height = review.settings.height;
            let part = find_change(picture_of(before), picture_of(now), height);
            let part = part.map_err(|error| failed(page, &error.to_string()))?;
            pages.push(RenderedPage {
                page: page.clone(),
                rendered: part.rendered,
                top: part.top,
                problems,
            });
        }
        Ok(PagesAnswer::Rendered(pages))
    }

    /// Opens a page of both versions for the user to use.
    pub fn open_live(
        &mut self,
        review: AppInReview,
        page: &AskedPage,
        listeners: Sides<Listener>,
    ) -> Result<LiveAnswer, RunningError> {
        if let Some(trust) = find_missing_trust(review.code, &self.data_folder, review.allowed)? {
            return Ok(LiveAnswer::NeedsTrust(trust));
        }
        let asked = review.asked();
        let folder = self.folder_of(review.app);
        let running = take_over(&mut self.running, &folder, review.used_by);
        running.follow(asked, review.code)?;
        let (to_before, to_now) = (Tries::new(listeners.before), Tries::new(listeners.now));
        let sides = self.browsers.try_each(review.settings, |program| {
            let browser = Browser {
                program: program.to_owned(),
                folder: folder.clone(),
                asked,
            };
            let open = |version: &mut RunningVersion, name, listen| {
                // The next one uses the same profile.
                version.live = None;
                let Some(server) = &version.server else {
                    return Ok(None);
                };
                let page = browser.open_live(server, page, name, listen)?;
                version.live = Some(page.running());
                Ok::<_, RunningError>(Some(page))
            };
            let (try_before, try_now) = (Try::default(), Try::default());
            let (before, now) = rayon::join(
                || open(&mut running.before, "before", to_before.listen(&try_before)),
                || open(&mut running.now, "now", to_now.listen(&try_now)),
            );
            let sides = Sides {
                before: before?,
                now: now?,
            };
            to_before.keep(&try_before);
            to_now.keep(&try_now);
            Ok(sides)
        })?;
        Ok(LiveAnswer::Opened(sides))
    }

    /// Null when the first browser of the settings works.
    pub fn browser_used_instead(&self) -> Option<OtherBrowser> {
        self.browsers.used_instead()
    }

    /// Also those that didn't answer before.
    pub fn try_all_browsers_again(&mut self) {
        self.browsers = Browsers::default();
    }

    /// Gives the open pages the code as it is now. They have to be loaded again to show it. Does nothing when these pages
    /// don't run any more.
    pub fn update_live(&mut self, review: AppInReview) -> Result<(), RunningError> {
        let asked = review.asked();
        let folder = self.folder_of(review.app);
        let running = self.running.get_mut(&folder);
        match running.filter(|app| app.used_by == review.used_by) {
            Some(app) => app.versions.follow(asked, review.code),
            None => Ok(()),
        }
    }

    /// Opens the app in a window, and waits until the user closes it. The browser remembers the user, and Offleash never
    /// sees a password. Gives back what the user has to say yes to first.
    pub fn sign_in(&mut self, review: AppInReview) -> Result<Option<Trust>, RunningError> {
        let missing = find_missing_trust(review.code, &self.data_folder, review.allowed)?;
        if missing.is_some() {
            return Ok(missing);
        }
        let asked = review.asked();
        let folder = self.folder_of(review.app);
        let program = self.browsers.choose(review.settings)?;
        let running = take_over(&mut self.running, &folder, review.used_by);
        running.now.follow(Some(review.code.version), asked)?;
        if let Some(server) = &running.now.server {
            let browser = Browser {
                program,
                folder,
                asked,
            };
            browser.sign_in(server)?;
        }
        Ok(None)
    }

    /// Shows a page of one version in the browser itself, such as for its developer tools. The version runs only after a yes
    /// of the user, so nothing happens without one.
    pub fn open_window(
        &mut self,
        app: &WebApp,
        used_by: UsedBy,
        settings: &WebSettings,
        limits: Limits,
        side: Side,
        page: &str,
    ) -> Result<(), RunningError> {
        let asked = Asked {
            root: &app.repository,
            app,
            web: settings,
            limits,
        };
        let folder = self.folder_of(app);
        let program = self.browsers.choose(settings)?;
        let running = take_over(&mut self.running, &folder, used_by);
        let (name, version) = match side {
            Side::Old => ("before", &mut running.before),
            Side::New => ("now", &mut running.now),
        };
        if let Some(server) = &version.server {
            let browser = Browser {
                program,
                folder,
                asked,
            };
            browser.open_window(server, page, name, &mut version.window)?;
        }
        Ok(())
    }

    /// Only what still runs for this review.
    pub fn stop(&mut self, used_by: UsedBy) {
        self.running.retain(|_, app| app.used_by != used_by);
    }

    fn folder_of(&self, app: &WebApp) -> PathBuf {
        let mut hash = Sha256::new();
        hash.update(app.repository.to_string_lossy().as_bytes());
        hash.update([0]);
        hash.update(&app.folder);
        // A short name, because packages have long paths.
        let hash = hash.finalize();
        let name = hash[..6].iter().map(|byte| format!("{byte:02x}"));
        self.data_folder.join(FOLDER).join(name.collect::<String>())
    }
}

/// What runs for another review stops first, also the pages that its user has open.
fn take_over<'a>(
    all: &'a mut HashMap<PathBuf, RunningApp>,
    folder: &Path,
    used_by: UsedBy,
) -> &'a mut BothVersions {
    if all.get(folder).is_some_and(|app| app.used_by != used_by) {
        all.remove(folder);
    }
    let version = |name: &str| RunningVersion::new(folder.join(name));
    let running = all.entry(folder.to_owned()).or_insert_with(|| RunningApp {
        used_by,
        versions: BothVersions {
            before: version("before"),
            now: version("now"),
        },
    });
    &mut running.versions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SettingsFile;

    fn app_in(folder: &str) -> WebApp {
        WebApp {
            repository: PathBuf::new(),
            folder: folder.to_owned(),
            install: Vec::new(),
            install_when_changed: Vec::new(),
            start: Vec::new(),
            environment: Default::default(),
            address: "http://localhost:5173/".to_owned(),
            pages: Vec::new(),
        }
    }

    #[test]
    fn only_page_code_of_the_app_can_change_a_page() {
        let settings = SettingsFile::in_folder(Path::new("")).read_or_defaults();
        let settings = settings.rendering.web;
        let app = app_in("web");
        assert!(app.has_page_code("web/src/App.jsx", &settings));
        assert!(!app.has_page_code("web/src/total.js", &settings));
        assert!(!app.has_page_code("website/App.jsx", &settings));
        assert!(app_in("").has_page_code("src/App.jsx", &settings));
    }

    #[test]
    fn a_page_is_found_by_its_address() {
        let app = app_in("");

        assert_eq!(app.address_of("/cart"), "http://localhost:5173/cart");
        assert_eq!(app.address_of("cart"), "http://localhost:5173/cart");
        assert_eq!(app.page_at("http://localhost:5173/cart?a=1"), "/cart?a=1");
        let elsewhere = "http://localhost:51730/cart";
        assert_eq!(app.page_at(elsewhere), elsewhere);
    }
}
