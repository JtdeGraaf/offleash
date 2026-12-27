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
mod version;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::comments::Side;
use crate::git::GitError;
use crate::rendering::running::failed;
use crate::rendering::web::browser::Browser;
use crate::rendering::web::compare::find_change;
use crate::rendering::web::live::{Listener, LivePage};
use crate::rendering::web::version::{Asked, RunningVersion};
use crate::rendering::{Rendered, RenderingError, find_before, find_missing_trust};
use crate::settings::{RenderingSettings, WebApp, WebSettings};
use crate::trust::{Trust, find_repository, is_at};
use crate::version::Compared;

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

/// The app of this repository, when the user set one up.
pub fn find_web_app(root: &Path, settings: &RenderingSettings) -> Result<Option<WebApp>, GitError> {
    let repository = find_repository(root)?;
    let mut apps = settings.web.apps.iter();
    Ok(apps
        .find(|app| is_at(&app.repository, &repository))
        .cloned())
}

/// The apps that run now.
pub struct WebApps {
    data_folder: PathBuf,
    running: HashMap<PathBuf, BothVersions>,
}

type BothVersions = Sides<RunningVersion>;

impl BothVersions {
    /// Runs the app in both, except in one that has no such app.
    fn follow(&mut self, asked: Asked, code: Compared) -> Result<(), RenderingError> {
        let start = find_before(code)?;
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
        }
    }

    /// `allowed` is what the user said yes to for this review.
    pub fn render(
        &mut self,
        code: Compared,
        app: &WebApp,
        settings: &RenderingSettings,
        allowed: Option<Trust>,
    ) -> Result<PagesAnswer, RenderingError> {
        if let Some(trust) = find_missing_trust(code, &self.data_folder, settings, allowed)? {
            return Ok(PagesAnswer::NeedsTrust(trust));
        }
        let asked = Asked {
            root: code.root,
            app,
            all: settings,
        };
        let folder = self.folder_of(app);
        let running = self.find_running(app);
        running.follow(asked, code)?;

        let browser = Browser { folder, asked };
        let pictures_of = |version: &RunningVersion, name| {
            let server = version.server.as_ref();
            let pictures = server.map(|server| browser.make_pictures(server, name));
            Ok::<_, RenderingError>(pictures.transpose()?.unwrap_or_default().into_iter())
        };
        let (before, now) = rayon::join(
            || pictures_of(&running.before, "before"),
            || pictures_of(&running.now, "now"),
        );
        let (mut before, mut now) = (before?, now?);
        let mut pages = Vec::new();
        for page in &app.pages {
            let part = find_change(before.next(), now.next(), settings.web.height);
            let part = part.map_err(|error| failed(page, &error.to_string()))?;
            pages.push(RenderedPage {
                page: page.clone(),
                rendered: part.rendered,
                top: part.top,
            });
        }
        Ok(PagesAnswer::Rendered(pages))
    }

    /// Opens a page of both versions for the user to use.
    pub fn open_live(
        &mut self,
        code: Compared,
        app: &WebApp,
        settings: &RenderingSettings,
        allowed: Option<Trust>,
        page: &AskedPage,
        listeners: Sides<Listener>,
    ) -> Result<LiveAnswer, RenderingError> {
        if let Some(trust) = find_missing_trust(code, &self.data_folder, settings, allowed)? {
            return Ok(LiveAnswer::NeedsTrust(trust));
        }
        let asked = Asked {
            root: code.root,
            app,
            all: settings,
        };
        let folder = self.folder_of(app);
        let running = self.find_running(app);
        running.follow(asked, code)?;
        let browser = Browser { folder, asked };
        let open = |version: &RunningVersion, name, listen| {
            let server = version.server.as_ref();
            server
                .map(|server| browser.open_live(server, page, name, listen))
                .transpose()
        };
        let (before, now) = rayon::join(
            || open(&running.before, "before", listeners.before),
            || open(&running.now, "now", listeners.now),
        );
        Ok(LiveAnswer::Opened(Sides {
            before: before?,
            now: now?,
        }))
    }

    /// Opens the app in a window, and waits until the user closes it. The browser remembers the user, and Offleash never
    /// sees a password. Gives back what the user has to say yes to first.
    pub fn sign_in(
        &mut self,
        code: Compared,
        app: &WebApp,
        settings: &RenderingSettings,
        allowed: Option<Trust>,
    ) -> Result<Option<Trust>, RenderingError> {
        let missing = find_missing_trust(code, &self.data_folder, settings, allowed)?;
        if missing.is_some() {
            return Ok(missing);
        }
        let asked = Asked {
            root: code.root,
            app,
            all: settings,
        };
        let folder = self.folder_of(app);
        let running = self.find_running(app);
        running.now.follow(Some(code.version), asked)?;
        if let Some(server) = &running.now.server {
            Browser { folder, asked }.sign_in(server)?;
        }
        Ok(None)
    }

    /// Shows a page of one version in the browser itself, such as for its developer tools. The version runs only after a yes
    /// of the user, so nothing happens without one.
    pub fn open_window(
        &mut self,
        app: &WebApp,
        settings: &RenderingSettings,
        side: Side,
        page: &str,
    ) -> Result<(), RenderingError> {
        let asked = Asked {
            root: &app.repository,
            app,
            all: settings,
        };
        let folder = self.folder_of(app);
        let running = self.find_running(app);
        let (name, version) = match side {
            Side::Old => ("before", &mut running.before),
            Side::New => ("now", &mut running.now),
        };
        if let Some(server) = &version.server {
            let browser = Browser { folder, asked };
            browser.open_window(server, page, name, &mut version.window)?;
        }
        Ok(())
    }

    pub fn stop(&mut self) {
        self.running.clear();
    }

    fn find_running(&mut self, app: &WebApp) -> &mut BothVersions {
        let folder = self.folder_of(app);
        let version = |name: &str| RunningVersion::new(folder.join(name));
        let running = self.running.entry(folder.clone());
        running.or_insert_with(|| BothVersions {
            before: version("before"),
            now: version("now"),
        })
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
