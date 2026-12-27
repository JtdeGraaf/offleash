//! Opens the browser of the user, for pictures, to sign in, or for pages to use.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use crate::previews::Picture;
use crate::rendering::RenderingError;
use crate::rendering::programs::find_first;
use crate::rendering::running::{failed, make_command, run};
use crate::rendering::server::Server;
use crate::rendering::web::version::Asked;

/// The folder in which the browser remembers the user.
const PROFILE: &str = "browser";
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
        let (name, command) = self.command(server, page, arguments, PROFILE)?;
        let said = run(&name, command, longest)?;
        Ok((name, said))
    }

    fn address_of(&self, page: &str) -> String {
        format!("{}{page}", self.asked.app.address.trim_end_matches('/'))
    }

    /// With the name of the browser.
    fn command(
        &self,
        server: &Server,
        page: &str,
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
            ("{address}", self.address_of(page)),
            ("{site}", site_of(&self.asked.app.address)),
            ("{server}", server.address.to_string()),
            ("{width}", web.width.to_string()),
            ("{height}", web.height.to_string()),
        ];
        let environment = Default::default();
        let mut command = make_command(&program, arguments, &environment, &values);
        command.current_dir(&self.folder);
        Ok((name.into_owned(), command))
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
