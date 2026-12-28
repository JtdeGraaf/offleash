//! Opens the browser of the user, for pictures, to sign in, or for pages to use.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use std::{fs, io};

use crate::platform::Family;
use crate::rendering::RenderingError;
use crate::rendering::programs::find_first;
use crate::rendering::running::{delete_after_stop, failed, make_command, run};
use crate::rendering::server::Server;
use crate::rendering::web::AskedPage;
use crate::rendering::web::live::{Listener, LivePage, PageSize};
use crate::rendering::web::pictures::{Drawing, PageOnPicture, PictureMaker};
use crate::rendering::web::version::Asked;

/// The folder in which the browser remembers the user.
const PROFILE: &str = "browser";
/// The browser makes them again. The last one belongs to a browser that runs.
const NOT_COPIED: [&str; 4] = ["Cache", "Code Cache", "GPUCache", "lockfile"];

/// The one of the user, with a memory of its own for each app.
pub struct Browser<'a> {
    pub folder: PathBuf,
    pub asked: Asked<'a>,
}

impl Browser<'_> {
    /// One of each page of the app. `version` is as in `open_live`.
    pub fn make_pictures(
        &self,
        server: &Server,
        version: &str,
    ) -> Result<Vec<PageOnPicture>, RenderingError> {
        let web = &self.asked.all.web;
        let profile = format!("{PROFILE}-picture-{version}");
        let asked = AskedPage {
            page: String::new(),
            sharpness: 1.,
        };
        let longest = Duration::from_secs(self.asked.all.longest_seconds);
        let start = |drawing| {
            replace_profile(&self.folder.join(PROFILE), &self.folder.join(&profile))
                .map_err(RenderingError::Folder)?;
            let (name, command) = self.command(server, &asked, &web.live_arguments, &profile)?;
            PictureMaker::start(name, command, drawing, longest)
        };
        let app = self.asked.app;
        let mut running = None;
        let mut pictures = Vec::new();
        for page in &app.pages {
            let address = app.address_of(page);
            let maker = match running.take() {
                Some(maker) => maker,
                None => start(Drawing::Everything)?,
            };
            if let Some(picture) = maker.make(&address, web)? {
                pictures.push(picture);
                running = Some(maker);
                continue;
            }
            // Its folder can only be used again after it stopped.
            drop(maker);
            pictures.extend(start(Drawing::Anything)?.make(&address, web)?);
        }
        Ok(pictures)
    }

    pub fn sign_in(&self, server: &Server) -> Result<(), RenderingError> {
        let web = &self.asked.all.web;
        let longest = Duration::from_secs(web.longest_sign_in_seconds);
        let page = self.asked.app.pages.first().map_or("/", String::as_str);
        let asked = AskedPage {
            page: page.to_owned(),
            sharpness: 1.,
        };
        let (name, command) = self.command(server, &asked, &web.window_arguments, PROFILE)?;
        run(&name, command, longest)?;
        Ok(())
    }

    /// A page that the user can use. `version` keeps the memories of both versions apart, because they run at the same time.
    /// Each starts with a copy of the one in which the user signed in.
    pub fn open_live(
        &self,
        server: &Server,
        asked: &AskedPage,
        version: &str,
        listen: Listener,
    ) -> Result<LivePage, RenderingError> {
        let web = &self.asked.all.web;
        let profile = format!("{PROFILE}-{version}");
        replace_profile(&self.folder.join(PROFILE), &self.folder.join(&profile))
            .map_err(RenderingError::Folder)?;
        let (name, command) = self.command(server, asked, &web.live_arguments, &profile)?;
        // Until it is on screen.
        let size = PageSize {
            width: web.width as f32,
            height: web.height as f32,
        };
        LivePage::open(
            &name,
            command,
            &self.asked.app.address_of(&asked.page),
            size,
            Duration::from_secs(self.asked.all.longest_seconds),
            listen,
        )
    }

    /// Shows a page in a window of its own, and doesn't wait for the user. `last` is the window from before.
    pub fn open_window(
        &self,
        server: &Server,
        page: &str,
        version: &str,
        last: &mut Option<BrowserWindow>,
    ) -> Result<(), RenderingError> {
        let web = &self.asked.all.web;
        let asked = AskedPage {
            page: page.to_owned(),
            sharpness: 1.,
        };
        let profile = format!("{PROFILE}-window-{version}");
        let arguments = &web.window_arguments;
        let (name, mut command) = self.command(server, &asked, arguments, &profile)?;
        if last.as_mut().is_some_and(|last| last.shows(server)) {
            // The browser that is open takes the page over, and this one stops right away.
            let longest = Duration::from_secs(self.asked.all.longest_seconds);
            run(&name, command, longest)?;
            return Ok(());
        }
        *last = None;
        replace_profile(&self.folder.join(PROFILE), &self.folder.join(&profile))
            .map_err(RenderingError::Folder)?;
        let started = Family::start(command.stdout(Stdio::null()).stderr(Stdio::null()));
        let (first, family) = started.map_err(|error| failed(&name, &error.to_string()))?;
        *last = Some(BrowserWindow {
            first,
            _family: family,
            server: server.address,
        });
        Ok(())
    }

    /// With the name of the browser.
    fn command(
        &self,
        server: &Server,
        asked: &AskedPage,
        arguments: &[String],
        profile: &str,
    ) -> Result<(String, Command), RenderingError> {
        let web = &self.asked.all.web;
        let program = find_first(&web.browsers);
        let program =
            program.ok_or_else(|| RenderingError::NotInstalled(web.browsers.join(", ")))?;
        let name = program.file_stem().unwrap_or_default().to_string_lossy();
        let profile = self.folder.join(profile);
        let values = vec![
            ("{profile}", profile.to_string_lossy().replace('\\', "/")),
            ("{address}", self.asked.app.address_of(&asked.page)),
            ("{site}", site_of(&self.asked.app.address)),
            ("{server}", server.address.to_string()),
            ("{width}", web.width.to_string()),
            ("{height}", web.height.to_string()),
            ("{sharpness}", asked.sharpness.to_string()),
        ];
        let environment = Default::default();
        let mut command = make_command(&program, arguments, &environment, &values);
        command.current_dir(&self.folder);
        Ok((name.into_owned(), command))
    }
}

/// It closes with the review, because its server stops then.
pub struct BrowserWindow {
    first: Child,
    _family: Family,
    /// The browser only knows the server it was started for.
    server: SocketAddr,
}

impl BrowserWindow {
    /// False after the user closed it.
    fn shows(&mut self, server: &Server) -> bool {
        self.server == server.address && matches!(self.first.try_wait(), Ok(None))
    }
}

/// Without a first one, the browser starts with an empty memory.
fn replace_profile(from: &Path, to: &Path) -> io::Result<()> {
    if to.exists() {
        delete_after_stop(|| fs::remove_dir_all(to))?;
    }
    if from.exists() {
        copy_profile(from, to)?;
    }
    Ok(())
}

fn copy_profile(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (kind, name) = (entry.file_type()?, entry.file_name());
        if NOT_COPIED.iter().any(|left_out| name == *left_out) {
            continue;
        }
        // A link only tells which browser uses it.
        if kind.is_dir() {
            copy_profile(&entry.path(), &to.join(name))?;
        } else if kind.is_file() {
            fs::copy(entry.path(), to.join(name))?;
        }
    }
    Ok(())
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
    fn a_new_copy_of_a_profile_has_nothing_of_the_last_one() {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("from"), folder.path().join("to"));
        fs::create_dir_all(from.join("Default/Cache")).unwrap();
        fs::write(from.join("Default/Cache/big"), "").unwrap();
        fs::write(from.join("Default/Cookies"), "signed in").unwrap();
        replace_profile(&from, &to).unwrap();
        fs::write(to.join("Default/Other"), "").unwrap();

        replace_profile(&from, &to).unwrap();

        let names = fs::read_dir(to.join("Default")).unwrap();
        let names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names, ["Cookies"]);
        assert_eq!(
            fs::read_to_string(to.join("Default/Cookies")).unwrap(),
            "signed in"
        );
    }

    #[test]
    fn a_site_has_a_name_and_a_port() {
        assert_eq!(site_of("http://localhost:5173"), "localhost:5173");
        assert_eq!(site_of("http://shop.local/app"), "shop.local:80");
    }
}
