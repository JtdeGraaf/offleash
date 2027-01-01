//! Pages of a web app, before and now. Both versions run from a copy, and share the backend that the settings name.
//!
//! The browser finds both at the address the app normally has, because a sign-in and a backend often only accept that one.

pub mod acting;
mod browser;
mod compare;
mod connection;
pub mod deployed;
pub mod elements;
mod happening;
pub mod keys;
pub mod live;
pub mod looking;
mod pictures;
pub mod setup;
pub mod shots;
mod starting;
mod trying;
mod version;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use sha2::{Digest as _, Sha256};

use crate::comments::Side;
use crate::git::GitError;
use crate::platform::without_path_mark;
use crate::previews::Rendered;
use crate::running::progress::{Followed, Log, Sides, Step, Working};
use crate::running::{RunningError, failed};
use crate::settings::{Limits, WebApp, WebSettings};
use crate::trust::{Trust, find_missing_trust, find_repository, is_at};
use crate::version::{Compared, Version};
use crate::web_apps::browser::Browser;
use crate::web_apps::compare::find_change;
use crate::web_apps::deployed::{DeployedCommit, find_deployed_commit, join};
use crate::web_apps::live::{Listener, LivePage};
pub use crate::web_apps::pictures::PageProblem;
use crate::web_apps::pictures::{MadePictures, PageOnPicture};
use crate::web_apps::trying::{Browsers, Tries, Try};
pub use crate::web_apps::trying::{FoundBrowser, OtherBrowser, find_browsers};
use crate::web_apps::version::{Asked, RunningVersion};

const FOLDER: &str = "web";

pub enum PagesAnswer {
    /// With what the versions run that are deployed. Null for one that Offleash started.
    Rendered(Vec<RenderedPage>, Sides<Option<DeployedCommit>>),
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
        self.has_file(path) && settings.page_code.is_match(path)
    }

    /// Values of the environment can be secrets, and agents never see them. Short ones are no secrets, and would make the
    /// text unreadable.
    pub fn hide_values(&self, text: &str) -> String {
        // A log can show only some lines of a value.
        let lines = self.environment.values().flat_map(|value| value.lines());
        let is_long = |line: &&str| line.replace(PORT, "").chars().count() >= SHORTEST_SECRET;
        let mut secrets: Vec<&str> = lines.map(str::trim).filter(is_long).collect();
        // One can be a part of another one.
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        secrets.into_iter().fold(text.to_owned(), hide)
    }

    /// Whether pages that are open can stay as they are after the user changed the setup.
    pub fn is_same_except_pages(&self, other: &Self) -> bool {
        let pages = self.pages.clone();
        *self
            == Self {
                pages,
                ..other.clone()
            }
    }

    fn has_file(&self, path: &str) -> bool {
        Path::new(path).starts_with(&self.folder)
    }

    /// Where this version runs already. Null when Offleash starts it.
    pub fn deployed_at(&self, side: Side) -> Option<&str> {
        let address = match side {
            Side::Old => &self.deployed.before,
            Side::New => &self.deployed.now,
        };
        (!address.is_empty()).then_some(address)
    }

    /// What the user calls it. Null without a name, and for a version that Offleash starts.
    pub fn deployed_name(&self, side: Side) -> Option<&str> {
        self.deployed_at(side)?;
        let name = match side {
            Side::Old => &self.deployed.before_name,
            Side::New => &self.deployed.now_name,
        };
        (!name.is_empty()).then_some(name)
    }

    pub fn has_deployed(&self) -> bool {
        [Side::Old, Side::New]
            .iter()
            .any(|side| self.deployed_at(*side).is_some())
    }

    /// Whether Offleash starts a version of it.
    pub fn runs_code(&self) -> bool {
        [Side::Old, Side::New]
            .iter()
            .any(|side| self.deployed_at(*side).is_none())
    }

    /// Whether the setup tells how to start it, also when it is deployed.
    pub fn can_run_code(&self) -> bool {
        !self.start.is_empty()
    }

    /// With this version started by Offleash, also when it is deployed.
    #[must_use]
    pub fn with_code_of(mut self, side: Side) -> Self {
        match side {
            Side::Old => self.deployed.before.clear(),
            Side::New => self.deployed.now.clear(),
        }
        self
    }

    /// Where the user finds this version in the browser.
    fn address_on(&self, side: Side) -> &str {
        self.deployed_at(side).unwrap_or(&self.address)
    }

    /// `page` is as in the settings, such as `/settings`.
    pub fn address_of(&self, side: Side, page: &str) -> String {
        join(self.address_on(side), page)
    }

    /// The other way around. An address outside of the app, such as where the user signs in, stays whole.
    pub fn page_at<'a>(&self, side: Side, address: &'a str) -> &'a str {
        let page = address.strip_prefix(self.address_on(side).trim_end_matches('/'));
        page.filter(|page| page.starts_with('/')).unwrap_or(address)
    }
}

/// What runs has the number of the port in it.
fn hide(text: String, secret: &str) -> String {
    if !secret.contains(PORT) {
        return text.replace(secret, HIDDEN);
    }
    let written = regex::escape(secret).replace(&regex::escape(PORT), r"(?:\{port\}|\d+)");
    match Regex::new(&written) {
        Ok(secret) => secret.replace_all(&text, HIDDEN).into_owned(),
        // Too long to look for, so nothing is shown.
        Err(_) => HIDDEN.to_owned(),
    }
}

impl PageProblem {
    /// Whether signing in can solve it.
    pub fn may_need_sign_in(&self) -> bool {
        matches!(
            self,
            Self::AsksToSignIn | Self::WentTo(_) | Self::Status(401 | 403)
        )
    }

    /// With a page of the app as in the settings.
    fn with_page_of(self, app: &WebApp, side: Side) -> Self {
        match self {
            Self::WentTo(address) => Self::WentTo(app.page_at(side, &address).to_owned()),
            other => other,
        }
    }
}

/// Those of this repository that the user set up.
pub fn find_web_apps(root: &Path, settings: &WebSettings) -> Result<Vec<WebApp>, GitError> {
    only_of_repository(root, settings.apps.clone())
}

pub fn only_of_repository(root: &Path, mut apps: Vec<WebApp>) -> Result<Vec<WebApp>, GitError> {
    let repository = find_repository(root)?;
    apps.retain(|app| is_at(&app.repository, &repository));
    Ok(apps)
}

/// The one in the same folder of the same repository, also when the repository is written in another way.
pub fn find_same_app<'a>(wanted: &WebApp, apps: &'a [WebApp]) -> Option<&'a WebApp> {
    let repository = fs::canonicalize(&wanted.repository).ok()?;
    let is_same =
        |app: &&WebApp| app.folder == wanted.folder && is_at(&app.repository, &repository);
    apps.iter().find(is_same)
}

/// How the settings write the repository of this folder.
pub fn repository_of(root: &Path) -> Result<PathBuf, GitError> {
    find_repository(root).map(|folder| {
        let folder = folder.to_string_lossy();
        PathBuf::from(without_path_mark(&folder))
    })
}

/// The one to show first: the first app with a change, or else the first one.
pub fn first_to_look_at(apps: &[WebApp], changed: &[&str]) -> Option<WebApp> {
    let is_changed = |app: &&WebApp| changed.iter().any(|path| app.has_file(path));
    apps.iter().find(is_changed).or(apps.first()).cloned()
}

/// What has to be done for each version, up to and including `last`.
pub fn steps_of(app: &WebApp, last: &[Step]) -> Sides<Vec<Step>> {
    Sides {
        before: steps_of_side(app, Side::Old, last),
        now: steps_of_side(app, Side::New, last),
    }
}

fn steps_of_side(app: &WebApp, side: Side, last: &[Step]) -> Vec<Step> {
    if app.deployed_at(side).is_some() {
        return last.to_vec();
    }
    let mut steps = vec![Step::Copying];
    steps.extend((!app.install.is_empty()).then_some(Step::Installing));
    steps.extend((!app.build.is_empty()).then_some(Step::Building));
    steps.push(Step::Starting);
    steps.extend(last);
    steps
}

/// Where each version of the app is, with the last lines of its log.
pub fn look_at(app: &WebApp, working: &Working, most_lines: usize) -> Sides<Option<Followed>> {
    working.look(most_lines, |said| app.hide_values(said))
}

/// In letters.
const SHORTEST_SECRET: usize = 3;

const HIDDEN: &str = "…";

/// Stands for the port in what the user wrote.
const PORT: &str = "{port}";

#[derive(Debug)]
pub enum TestAnswer {
    /// The app works. With the problem of its first page.
    Works(Option<PageProblem>),
    /// Nothing was started, because the user has to decide first.
    NeedsTrust(Trust),
}

/// Who uses an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsedBy {
    /// With a number that tells the reviews apart.
    Review(u64),
    Test,
}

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
    /// Tells how far it is.
    pub working: &'a Working,
}

impl<'a> AppInReview<'a> {
    fn asked(&self) -> Asked<'a> {
        Asked {
            root: self.code.root,
            app: self.app,
            web: self.settings,
            limits: self.limits,
            working: self.working,
            may_restart: true,
        }
    }

    /// What the user has to say yes to first. A version that is deployed runs nothing of the repository on this PC.
    fn find_missing_trust(&self, data_folder: &Path) -> Result<Option<Trust>, RunningError> {
        if !self.app.runs_code() {
            return Ok(None);
        }
        Ok(find_missing_trust(self.code, data_folder, self.allowed)?)
    }

    fn find_deployed_commit(&self, side: Side, said: Option<&str>) -> Option<DeployedCommit> {
        self.app.deployed_at(side)?;
        let found = said.map(|said| find_deployed_commit(self.code, side, said));
        // The pages are worth seeing without it.
        Some(found.and_then(Result::ok).unwrap_or_default())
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
        let start = match asked.app.deployed_at(Side::Old) {
            Some(_) => None,
            None => code.find_before()?,
        };
        let (before, now) = rayon::join(
            || self.before.follow(start.as_ref(), asked),
            || self.now.follow(Some(code.version), asked),
        );
        before.and(now)
    }

    fn of(&mut self, side: Side) -> &mut RunningVersion {
        match side {
            Side::Old => &mut self.before,
            Side::New => &mut self.now,
        }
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
        if let Some(trust) = review.find_missing_trust(&self.data_folder)? {
            return Ok(PagesAnswer::NeedsTrust(trust));
        }
        let asked = review.asked();
        let folder = self.folder_of(review.app);
        let running = take_over(&mut self.running, &folder, review.used_by);
        running.follow(asked, review.code)?;

        let (before, now) =
            self.browsers
                .try_each(&review.settings.for_app(review.app), |program| {
                    let browser = Browser::new(program, &folder, asked);
                    let pictures_of = |version: &RunningVersion| {
                        let Some(site) = version.site(review.app) else {
                            return Ok(MadePictures::default());
                        };
                        version.start_step(Step::TakingPictures, asked)?;
                        let pictures = browser.make_pictures(&site, version.name());
                        pictures.inspect_err(|_| asked.working.fail(version.side))
                    };
                    let (before, now) = rayon::join(
                        || pictures_of(&running.before),
                        || pictures_of(&running.now),
                    );
                    Ok((before?, now?))
                })?;
        let deployed = Sides {
            before: review.find_deployed_commit(Side::Old, before.about_commit.as_deref()),
            now: review.find_deployed_commit(Side::New, now.about_commit.as_deref()),
        };
        let (mut before, mut now) = (before.pages.into_iter(), now.pages.into_iter());
        let mut pages = Vec::new();
        for page in &review.app.pages {
            let (before, now) = (before.next(), now.next());
            let problem_of = |made: &Option<PageOnPicture>| made.as_ref()?.problem.clone();
            let problems = Sides {
                before: problem_of(&before).map(|one| one.with_page_of(review.app, Side::Old)),
                now: problem_of(&now).map(|one| one.with_page_of(review.app, Side::New)),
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
        Ok(PagesAnswer::Rendered(pages, deployed))
    }

    /// Opens a page of both versions for the user to use.
    pub fn open_live(
        &mut self,
        review: AppInReview,
        page: &AskedPage,
        listeners: Sides<Listener>,
    ) -> Result<LiveAnswer, RunningError> {
        if let Some(trust) = review.find_missing_trust(&self.data_folder)? {
            return Ok(LiveAnswer::NeedsTrust(trust));
        }
        let asked = review.asked();
        let folder = self.folder_of(review.app);
        let running = take_over(&mut self.running, &folder, review.used_by);
        running.follow(asked, review.code)?;
        let (to_before, to_now) = (Tries::new(listeners.before), Tries::new(listeners.now));
        let sides = self
            .browsers
            .try_each(&review.settings.for_app(review.app), |program| {
                let browser = Browser::new(program, &folder, asked);
                let open = |version: &mut RunningVersion, listen| {
                    // The next one uses the same profile.
                    version.live = None;
                    let Some(site) = version.site(review.app) else {
                        return Ok(None);
                    };
                    version.start_step(Step::Opening, asked)?;
                    let page = browser.open_live(&site, page, version.name(), listen);
                    let page = page.inspect_err(|_| asked.working.fail(version.side))?;
                    version.live = Some(page.running());
                    Ok::<_, RunningError>(Some(page))
                };
                let (try_before, try_now) = (Try::default(), Try::default());
                let (before, now) = rayon::join(
                    || open(&mut running.before, to_before.listen(&try_before)),
                    || open(&mut running.now, to_now.listen(&try_now)),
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

    /// Tries a setup with the code that is in this folder of the repository now, up to a picture of the first page.
    /// Nothing goes on after it.
    pub fn test(
        &mut self,
        root: &Path,
        app: &WebApp,
        settings: &WebSettings,
        limits: Limits,
        allowed: Option<Trust>,
        working: &Working,
    ) -> Result<TestAnswer, RunningError> {
        let version = &Version::Worktree;
        // Everything up to the latest commit runs.
        let base = "HEAD";
        let code = Compared {
            root,
            version,
            base,
        };
        // Only the version now is started for it.
        if app.deployed_at(Side::New).is_none()
            && let Some(trust) = find_missing_trust(code, &self.data_folder, allowed)?
        {
            return Ok(TestAnswer::NeedsTrust(trust));
        }
        let mut first_page = app.clone();
        first_page.pages.truncate(1);
        let asked = Asked {
            root,
            app: &first_page,
            web: settings,
            limits,
            working,
            may_restart: true,
        };
        let folder = self.folder_of(app);
        let running = take_over(&mut self.running, &folder, UsedBy::Test);
        let mut sides = vec![Side::New];
        // It only has to be opened.
        sides.extend(app.deployed_at(Side::Old).map(|_| Side::Old));
        let look = |side: Side| {
            let tested = running.of(side);
            tested.follow(Some(version), asked)?;
            let Some(site) = tested.site(app) else {
                working.fail(side);
                return Err(RunningError::NoFolder(app.folder.clone()));
            };
            let mut pictures = self.browsers.try_each(&settings.for_app(app), |program| {
                tested.start_step(Step::TakingPictures, asked)?;
                let browser = Browser::new(program, &folder, asked);
                let pictures = browser.make_pictures(&site, tested.name());
                pictures.inspect_err(|_| working.fail(side))
            })?;
            Ok(pictures.pages.pop().and_then(|first| first.problem))
        };
        let tested: Result<Vec<_>, RunningError> = sides.into_iter().map(look).collect();
        let tested =
            tested.map(|problems| TestAnswer::Works(problems.into_iter().flatten().next()));
        self.stop(UsedBy::Test);
        tested
    }

    /// What the programs of one version said the last time, at most this many lines.
    pub fn read_log(&self, app: &WebApp, side: Side, most_lines: usize) -> String {
        let version = RunningVersion::new(side, &self.folder_of(app));
        app.hide_values(&Log(&version.log_file()).read_end(most_lines))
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
    /// don't run any more. Only with `may_restart` it can start again, which can take what the user typed in it. Gives back what the user has to say yes to first, such as after a commit of someone else.
    pub fn update_live(
        &mut self,
        review: AppInReview,
        may_restart: bool,
    ) -> Result<Option<Trust>, RunningError> {
        let missing = review.find_missing_trust(&self.data_folder)?;
        if missing.is_some() {
            return Ok(missing);
        }
        let asked = Asked {
            may_restart,
            ..review.asked()
        };
        let folder = self.folder_of(review.app);
        let running = self.running.get_mut(&folder);
        if let Some(app) = running.filter(|app| app.used_by == review.used_by) {
            app.versions.follow(asked, review.code)?;
        }
        Ok(None)
    }

    /// Opens this version in a window, and waits until the user closes it. The browser remembers the user for both versions,
    /// and Offleash never sees a password. Gives back what the user has to say yes to first.
    pub fn sign_in(
        &mut self,
        review: AppInReview,
        side: Side,
    ) -> Result<Option<Trust>, RunningError> {
        // The other version doesn't run for it.
        if review.app.deployed_at(side).is_none() {
            let missing = review.find_missing_trust(&self.data_folder)?;
            if missing.is_some() {
                return Ok(missing);
            }
        }
        let asked = review.asked();
        let folder = self.folder_of(review.app);
        let program = self.browsers.choose(&review.settings.for_app(review.app))?;
        let running = take_over(&mut self.running, &folder, review.used_by).of(side);
        let before = match side {
            Side::Old if review.app.deployed_at(side).is_none() => review.code.find_before()?,
            Side::Old | Side::New => None,
        };
        let version = match side {
            Side::Old => before.as_ref(),
            Side::New => Some(review.code.version),
        };
        running.follow(version, asked)?;
        if let Some(site) = running.site(review.app) {
            let browser = Browser::new(&program, &folder, asked);
            running.start_step(Step::SigningIn, asked)?;
            let signed_in = browser.sign_in(&site, Log(&running.log_file()));
            signed_in.inspect_err(|_| asked.working.fail(side))?;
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
            working: &Working::default(),
            may_restart: false,
        };
        let folder = self.folder_of(app);
        let program = self.browsers.choose(&settings.for_app(app))?;
        let running = self.running.get_mut(&folder);
        let running = running.filter(|app| app.used_by == used_by);
        let running = running.ok_or(RunningError::NotRunning)?;
        let version = running.versions.of(side);
        let name = version.name();
        let site = version.site(app).ok_or(RunningError::NotRunning)?;
        let browser = Browser::new(&program, &folder, asked);
        browser.open_window(&site, page, name, &mut version.window)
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
    let running = all.entry(folder.to_owned()).or_insert_with(|| RunningApp {
        used_by,
        versions: BothVersions {
            before: RunningVersion::new(Side::Old, folder),
            now: RunningVersion::new(Side::New, folder),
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
            build: Vec::new(),
            build_when_changed: Vec::new(),
            built_folders: Vec::new(),
            browser: String::new(),
            start: Vec::new(),
            environment: Default::default(),
            address: "http://localhost:5173/".to_owned(),
            pages: Vec::new(),
            deployed: Default::default(),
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
    fn no_part_of_a_value_is_shown() {
        let mut app = app_in("");
        let values = [
            ("TOKEN", "abc"),
            ("LONGER", "abcdef"),
            ("ADDRESS", "http://me:pass@localhost:{port}/"),
            ("KEY", "-----BEGIN\nfirst=\nEND"),
            ("PORT", "{port}"),
            ("DEBUG", "1"),
        ];
        app.environment = values
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .into();

        let hidden = |text: &str| app.hide_values(text);
        assert_eq!(hidden("abcdef and abc"), "… and …");
        assert_eq!(hidden("at http://me:pass@localhost:5123/"), "at …");
        assert_eq!(hidden("at http://me:pass@localhost:{port}/"), "at …");
        assert_eq!(hidden("only first= here"), "only … here");
        assert_eq!(hidden("1 server on port 5123"), "1 server on port 5123");
    }

    #[test]
    fn a_page_is_found_by_its_address() {
        let mut app = app_in("");

        let now = Side::New;
        assert_eq!(app.address_of(now, "/cart"), "http://localhost:5173/cart");
        let address = "http://localhost:5173/cart?a=1";
        assert_eq!(app.page_at(now, address), "/cart?a=1");
        let elsewhere = "http://localhost:51730/cart";
        assert_eq!(app.page_at(now, elsewhere), elsewhere);

        app.deployed.before = "https://test.shop".to_owned();
        let deployed = "https://test.shop/cart";
        assert_eq!(app.address_of(Side::Old, "/cart"), deployed);
        assert_eq!(app.page_at(Side::Old, deployed), "/cart");
        assert_eq!(app.page_at(now, deployed), deployed);
    }

    #[test]
    fn code_only_runs_for_a_version_without_an_address() {
        let mut app = app_in("");
        app.deployed.before = "https://test.shop".to_owned();
        assert_eq!(app.deployed_name(Side::Old), None);
        app.deployed.before_name = "Test".to_owned();
        assert_eq!(app.deployed_name(Side::Old), Some("Test"));
        let exact = app.clone().with_code_of(Side::Old);
        assert_eq!(exact.deployed_name(Side::Old), None);
        assert!(app.runs_code());
        let steps = steps_of(&app, &[Step::Opening]);
        assert_eq!(steps.before, [Step::Opening]);
        assert_eq!(steps.now, [Step::Copying, Step::Starting, Step::Opening]);

        app.deployed.now = "https://pull-7.shop".to_owned();
        assert!(!app.runs_code());

        let app = app.with_code_of(Side::New);
        assert_eq!(app.deployed_at(Side::Old), Some("https://test.shop"));
        assert_eq!(app.deployed_at(Side::New), None);
    }
}
