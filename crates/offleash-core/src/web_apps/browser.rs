//! Opens the browser of the user, for pictures, to sign in, or for pages to use.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{fs, io};

use crate::platform::Family;
use crate::running::RunningError;
use crate::running::progress::Log;
use crate::running::{delete_after_stop, failed, make_command, run, run_and_log};
use crate::web_apps::AskedPage;
use crate::web_apps::deployed::Site;
use crate::web_apps::live::{Listener, LivePage, PageSize, WithoutAnswer};
use crate::web_apps::pictures::{Drawing, MadePictures, PageOnPicture, PageProblem, PictureMaker};
use crate::web_apps::starting::Start;
use crate::web_apps::trying::name_of;
use crate::web_apps::version::Asked;

/// The folder in which the browser remembers the user.
const PROFILE: &str = "browser";
/// The browser makes them again. The last one belongs to a browser that runs.
const NOT_COPIED: [&str; 4] = ["Cache", "Code Cache", "GPUCache", "lockfile"];

/// The one of the user, with a memory of its own for each app.
pub struct Browser<'a> {
    program: PathBuf,
    folder: PathBuf,
    asked: Asked<'a>,
}

impl<'a> Browser<'a> {
    pub fn new(program: &Path, folder: &Path, asked: Asked<'a>) -> Self {
        Self {
            program: program.to_owned(),
            folder: folder.to_owned(),
            asked,
        }
    }

    /// One of each page of the app. `version` is as in `open_live`.
    pub fn make_pictures(&self, site: &Site, version: &str) -> Result<MadePictures, RunningError> {
        let web = self.asked.web;
        let profile = format!("{PROFILE}-picture-{version}");
        let asked = AskedPage {
            page: String::new(),
            sharpness: 1.,
        };
        let longest = Duration::from_secs(self.asked.limits.longest_seconds);
        let start = |drawing| {
            replace_profile(&self.folder.join(PROFILE), &self.folder.join(&profile))
                .map_err(RunningError::Folder)?;
            PictureMaker::start(self.prepare(site, &asked, &profile), drawing)
        };
        let app = self.asked.app;
        let mut running = None;
        let mut pictures = Vec::new();
        let mut about_commit = None;
        for page in &app.pages {
            self.asked.working.check()?;
            let address = site.address_of(page);
            let maker = match running.take() {
                Some(maker) => maker,
                None => start(Drawing::Everything)?,
            };
            let started = Instant::now();
            let made = match maker.make(&address, web) {
                Ok(Some(picture)) => {
                    running = Some(maker);
                    Ok(Some(picture))
                }
                Ok(None) => {
                    // Its folder can only be used again after it stopped.
                    drop(maker);
                    start(Drawing::Anything)?.make(&address, web)
                }
                Err(error) => Err(error),
            };
            match made {
                Ok(Some(PageOnPicture {
                    problem: Some(problem @ PageProblem::NoAnswer(_)),
                    ..
                })) if site.is_deployed() => {
                    // It can take long to find that out, and it is the same for the other pages.
                    pictures
                        .resize_with(app.pages.len(), || PageOnPicture::without(problem.clone()));
                    break;
                }
                Ok(Some(PageOnPicture {
                    problem: Some(PageProblem::NoAnswer(reason)),
                    ..
                })) => return Err(failed(&name_of(&self.program), &reason)),
                Ok(picture) => pictures.extend(picture),
                // The other pages can still be fine.
                Err(_) if started.elapsed() >= longest => pictures.push(PageOnPicture::without(
                    PageProblem::NeverReady(longest.as_secs()),
                )),
                Err(error) => return Err(error),
            }
            if let (Some(maker), None) = (&running, &about_commit) {
                about_commit = self.commit_page(site).and_then(|page| maker.read(&page));
            }
        }
        Ok(MadePictures {
            pages: pictures,
            about_commit,
        })
    }

    /// Null when the app doesn't tell, or when it is known already.
    fn commit_page(&self, site: &Site) -> Option<String> {
        let page = &self.asked.app.deployed.commit_page;
        (site.is_deployed() && !page.is_empty()).then(|| site.address_of(page))
    }

    pub fn sign_in(&self, site: &Site, log: Log) -> Result<(), RunningError> {
        let web = self.asked.web;
        let longest = Duration::from_secs(web.longest_sign_in_seconds);
        let page = self.asked.app.pages.first().map_or("/", String::as_str);
        let asked = AskedPage {
            page: page.to_owned(),
            sharpness: 1.,
        };
        let (name, command) = self.command(site, &asked, &web.window_arguments, PROFILE);
        run_and_log(&name, command, log, longest, self.asked.working)
    }

    /// A page that the user can use. `version` keeps the memories of both versions apart, because they run at the same time.
    /// Each starts with a copy of the one in which the user signed in.
    pub fn open_live(
        &self,
        site: &Site,
        asked: &AskedPage,
        version: &str,
        listen: Listener,
    ) -> Result<LivePage, RunningError> {
        let web = self.asked.web;
        let profile = format!("{PROFILE}-{version}");
        replace_profile(&self.folder.join(PROFILE), &self.folder.join(&profile))
            .map_err(RunningError::Folder)?;
        // Until it is on screen.
        let size = PageSize {
            width: web.width as f32,
            height: web.height as f32,
        };
        LivePage::open(
            self.prepare(site, asked, &profile),
            &site.address_of(&asked.page),
            size,
            listen,
            if site.is_deployed() {
                WithoutAnswer::StaysOpen
            } else {
                WithoutAnswer::Fails
            },
        )
    }

    /// Shows a page in a window of its own, and doesn't wait for the user. `last` is the window from before.
    pub fn open_window(
        &self,
        site: &Site,
        page: &str,
        version: &str,
        last: &mut Option<BrowserWindow>,
    ) -> Result<(), RunningError> {
        let web = self.asked.web;
        let asked = AskedPage {
            page: page.to_owned(),
            sharpness: 1.,
        };
        let profile = format!("{PROFILE}-window-{version}");
        let arguments = &web.window_arguments;
        let (name, mut command) = self.command(site, &asked, arguments, &profile);
        if last.as_mut().is_some_and(|last| last.shows(site)) {
            // The browser that is open takes the page over, and this one stops right away.
            let longest = Duration::from_secs(self.asked.limits.longest_seconds);
            run(&name, command, longest)?;
            return Ok(());
        }
        *last = None;
        replace_profile(&self.folder.join(PROFILE), &self.folder.join(&profile))
            .map_err(RunningError::Folder)?;
        let started = Family::start(command.stdout(Stdio::null()).stderr(Stdio::null()));
        let (first, family) = started.map_err(|error| failed(&name, &error.to_string()))?;
        *last = Some(BrowserWindow {
            first,
            _family: family,
            site: site.clone(),
        });
        Ok(())
    }

    /// One without a window.
    fn prepare(&self, site: &Site, asked: &AskedPage, profile: &str) -> Start {
        let web = self.asked.web;
        let (name, command) = self.command(site, asked, &web.live_arguments, profile);
        Start {
            name,
            command,
            log: self.folder.join(format!("{profile}.log")),
            longest_start: Duration::from_secs(web.longest_browser_start_seconds),
            longest_answer: Duration::from_secs(self.asked.limits.longest_seconds),
            working: self.asked.working.clone(),
        }
    }

    /// With the name of the browser.
    fn command(
        &self,
        site: &Site,
        asked: &AskedPage,
        arguments: &[String],
        profile: &str,
    ) -> (String, Command) {
        let web = self.asked.web;
        let profile = self.folder.join(profile);
        let server = site.server.map(|server| server.to_string());
        // Without a server of Offleash, the browser goes to the address itself.
        let arguments = arguments.iter();
        let arguments = arguments.filter(|one| server.is_some() || !one.contains("{server}"));
        let arguments: Vec<String> = arguments.cloned().collect();
        let values = vec![
            ("{profile}", profile.to_string_lossy().replace('\\', "/")),
            ("{address}", site.address_of(&asked.page)),
            ("{site}", site_of(&site.address)),
            ("{server}", server.unwrap_or_default()),
            ("{width}", web.width.to_string()),
            ("{height}", web.height.to_string()),
            ("{sharpness}", asked.sharpness.to_string()),
        ];
        let environment = Default::default();
        let mut command = make_command(&self.program, &arguments, &environment, &values);
        command.current_dir(&self.folder);
        (name_of(&self.program), command)
    }
}

/// It closes with the review.
pub struct BrowserWindow {
    first: Child,
    _family: Family,
    /// The browser only knows the server it was started for.
    site: Site,
}

impl BrowserWindow {
    /// False after the user closed it.
    fn shows(&mut self, site: &Site) -> bool {
        self.site == *site && matches!(self.first.try_wait(), Ok(None))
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
    let (scheme, site) = address.split_once("://").unwrap_or(("http", address));
    let site = site.split('/').next().unwrap_or(site);
    if site.contains(':') {
        site.to_owned()
    } else {
        let port = if scheme == "https" { 443 } else { 80 };
        format!("{site}:{port}")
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
        assert_eq!(site_of("https://shop.local/app"), "shop.local:443");
    }
}
