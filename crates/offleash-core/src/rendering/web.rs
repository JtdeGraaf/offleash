//! Pages of a web app, before and now. Both versions run from a copy, and share the backend that the settings name.
//!
//! The browser finds both at the address the app normally has, because a sign-in and a backend often only accept that one.

mod version;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use crate::git::GitError;
use crate::previews::Picture;
use crate::rendering::programs::find_first;
use crate::rendering::running::{failed, make_command, run};
use crate::rendering::server::Server;
use crate::rendering::web::version::{Asked, RunningVersion};
use crate::rendering::{Rendered, RenderingError, find_before, find_missing_trust};
use crate::settings::{RenderingSettings, WebApp};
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
    pub rendered: Rendered,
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

struct BothVersions {
    before: RunningVersion,
    now: RunningVersion,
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
        let start = find_before(code)?;
        let folder = self.folder_of(app);
        let running = self.find_running(app);
        let (before, now) = rayon::join(
            || match &start {
                Some(version) => running.before.follow(version, asked),
                None => Ok(false),
            },
            || running.now.follow(code.version, asked),
        );
        let (has_before, has_now) = (before?, now?);

        let browser = Browser { folder, asked };
        let mut pages = Vec::new();
        for page in &app.pages {
            let picture_of = |has_app: bool, version: &RunningVersion| match &version.server {
                Some(server) if has_app => browser.make_picture(server, page).map(Some),
                _ => Ok(None),
            };
            let rendered = Rendered {
                before: picture_of(has_before, &running.before)?,
                now: picture_of(has_now, &running.now)?,
            };
            pages.push(RenderedPage {
                page: page.clone(),
                rendered,
            });
        }
        Ok(PagesAnswer::Rendered(pages))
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
        running.now.follow(code.version, asked)?;
        if let Some(server) = &running.now.server {
            Browser { folder, asked }.sign_in(server)?;
        }
        Ok(None)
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

/// The one of the user, with a memory of its own for each app.
struct Browser<'a> {
    folder: PathBuf,
    asked: Asked<'a>,
}

impl Browser<'_> {
    fn make_picture(&self, server: &Server, page: &str) -> Result<Picture, RenderingError> {
        let picture = self.folder.join("picture.png");
        // The one before it.
        let _ = fs::remove_file(&picture);
        let web = &self.asked.all.web;
        let longest = Duration::from_secs(self.asked.all.longest_seconds);
        let (name, said) = self.open(server, page, &web.picture_arguments, longest)?;
        let content = fs::read(&picture).map_err(|_| failed(&name, &said))?;
        Ok(Picture {
            format: "png".to_owned(),
            content,
        })
    }

    fn sign_in(&self, server: &Server) -> Result<(), RenderingError> {
        let web = &self.asked.all.web;
        let longest = Duration::from_secs(web.longest_sign_in_seconds);
        let page = self.asked.app.pages.first().map_or("/", String::as_str);
        self.open(server, page, &web.sign_in_arguments, longest)?;
        Ok(())
    }

    /// The name of the browser, and what it says.
    fn open(
        &self,
        server: &Server,
        page: &str,
        arguments: &[String],
        longest: Duration,
    ) -> Result<(String, String), RenderingError> {
        let web = &self.asked.all.web;
        let program = find_first(&web.browsers);
        let program =
            program.ok_or_else(|| RenderingError::NotInstalled(web.browsers.join(", ")))?;
        let name = program.file_stem().unwrap_or_default().to_string_lossy();
        let text = |name: &str| {
            let path = self.folder.join(name);
            path.to_string_lossy().replace('\\', "/")
        };
        let address = self.asked.app.address.trim_end_matches('/');
        let values = vec![
            ("{picture}", text("picture.png")),
            ("{profile}", text("browser")),
            ("{address}", format!("{address}{page}")),
            ("{site}", site_of(address)),
            ("{server}", server.address.to_string()),
            ("{width}", web.width.to_string()),
            ("{height}", web.height.to_string()),
        ];
        let environment = Default::default();
        let mut command = make_command(&program, arguments, &environment, &values);
        command.current_dir(&self.folder);
        let said = run(&name, command, longest)?;
        Ok((name.into_owned(), said))
    }
}

/// The name and port of an address.
fn site_of(address: &str) -> String {
    let site = address.split_once("://").map_or(address, |(_, site)| site);
    let site = site.split('/').next().unwrap_or(site);
    if site.contains(':') {
        site.to_owned()
    } else {
        format!("{site}:80")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_has_a_name_and_a_port() {
        assert_eq!(site_of("http://localhost:5173"), "localhost:5173");
        assert_eq!(site_of("http://shop.local/app"), "shop.local:80");
    }
}
