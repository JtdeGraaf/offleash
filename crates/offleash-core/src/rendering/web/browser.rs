//! Opens the browser of the user, for pictures, to sign in, or for pages to use.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use std::{fs, io};

use crate::platform::Family;
use crate::previews::Picture;
use crate::rendering::RenderingError;
use crate::rendering::programs::find_first;
use crate::rendering::running::{failed, make_command, run};
use crate::rendering::server::Server;
use crate::rendering::web::AskedPage;
use crate::rendering::web::live::{Listener, LivePage, PageSize};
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
    pub fn make_picture(&self, server: &Server, page: &str) -> Result<Picture, RenderingError> {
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

    pub fn sign_in(&self, server: &Server) -> Result<(), RenderingError> {
        let web = &self.asked.all.web;
        let longest = Duration::from_secs(web.longest_sign_in_seconds);
        let page = self.asked.app.pages.first().map_or("/", String::as_str);
        self.open(server, page, &web.window_arguments, longest)?;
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
        copy_profile(&self.folder.join(PROFILE), &self.folder.join(&profile))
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
        copy_profile(&self.folder.join(PROFILE), &self.folder.join(&profile))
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

    /// The name of the browser, and what it says.
    fn open(
        &self,
        server: &Server,
        page: &str,
        arguments: &[String],
        longest: Duration,
    ) -> Result<(String, String), RenderingError> {
        let asked = AskedPage {
            page: page.to_owned(),
            sharpness: 1.,
        };
        let (name, command) = self.command(server, &asked, arguments, PROFILE)?;
        let said = run(&name, command, longest)?;
        Ok((name, said))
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
        let text = |name: &str| {
            let path = self.folder.join(name);
            path.to_string_lossy().replace('\\', "/")
        };
        let values = vec![
            ("{picture}", text("picture.png")),
            ("{profile}", text(profile)),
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

/// Replaces the last copy. Without a first one, the browser starts with an empty memory.
fn copy_profile(from: &Path, to: &Path) -> io::Result<()> {
    if to.exists() {
        fs::remove_dir_all(to)?;
    }
    if !from.exists() {
        return Ok(());
    }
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
        copy_profile(&from, &to).unwrap();
        fs::write(to.join("Default/Other"), "").unwrap();

        copy_profile(&from, &to).unwrap();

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
