//! The tools for the pages of web apps: to set an app up, and to use its pages before and now.

use std::collections::BTreeMap;
use std::fs;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{schemars, tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use crate::comments::WorktreeKey;
use crate::database::DatabaseError;
use crate::mcp::{OffleashTools, as_text, ask_for_window, find_key};
use crate::page_requests::{
    Answer, PageRequest, PageRequests, Versions, WantedPages, WantedPicture,
};
use crate::settings::{DeployedApp, SettingsFile, WebApp};
use crate::web_apps::acting::Action;
use crate::web_apps::looking::{Looking, Until, Waiting};
use crate::web_apps::setup::{check, with_own_values};
use crate::web_apps::{find_web_apps, repository_of};
use crate::window::WindowRequest;

/// A review that is open looks more often than this.
const LONGEST_WAIT_FOR_TAKING: Duration = Duration::from_millis(1500);
const LONGEST_WAIT_FOR_OPENING: Duration = Duration::from_secs(20);
/// Many AI tools stop waiting after a minute. Installing can take longer, so the agent looks again then.
const LONGEST_WAIT_FOR_ANSWER: Duration = Duration::from_secs(45);
/// To tell how far it is, after that.
const LONGEST_WAIT_FOR_STATE: Duration = Duration::from_secs(8);
/// Another program can be writing in the database.
const LONGEST_WAIT_FOR_DATABASE: Duration = Duration::from_secs(15);
/// Of what an agent waits for on a page. It has to end before the wait for the answer, with the search for
/// a button before it and the moment that the page gets after it.
const WAIT_SECONDS: RangeInclusive<u64> = 1..=20;
const USUAL_WAIT_SECONDS: u64 = 15;
/// In bytes. AI tools refuse a larger one.
const LARGEST_PICTURE: usize = 3_500_000;
/// Of a page, in pixels.
const WIDTHS: RangeInclusive<usize> = 200..=4000;
const PAUSE_BETWEEN_LOOKS: Duration = Duration::from_millis(50);

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct InFolder {
    /// The absolute path of the worktree.
    folder: PathBuf,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ProposeWebApp {
    /// The absolute path of the worktree.
    folder: PathBuf,
    /// The folder of the app, from the top of the repository, with slashes, such as packages/web. Empty for the top.
    app_folder: String,
    /// The command to install packages, as a program and its arguments. It runs in the folder of the app. Empty for none.
    install: Vec<String>,
    /// Files, from the folder of the app. After a change in one, the packages are installed again. Such as the lock file,
    /// which can also be ../../yarn.lock.
    install_when_changed: Vec<String>,
    /// A command that runs after installing, such as to build packages of the same repository that the app uses. Leave out
    /// when there is nothing to build.
    build: Option<Vec<String>>,
    /// Patterns for files, such as packages/shared/**. After a change in one, it builds again. Leave out for all files.
    build_when_changed: Option<Vec<String>>,
    /// The names of the folders that the build makes, such as dist, so they are kept.
    built_folders: Option<Vec<String>>,
    /// The command that starts the server for developing. Offleash fills in {port}, because both versions run at the same
    /// time. Without a shell, so give `cmd /c` or `sh -c` yourself where that is needed. Empty only when both versions run
    /// somewhere already.
    start: Vec<String>,
    /// More environment for the commands. {port} is filled in here too. Only for what is not secret: leave out a name to
    /// let the user fill in its value or keep the value they have.
    environment: Option<BTreeMap<String, String>>,
    /// The address that the user opens the app at, such as http://localhost:5173. The browser goes to the right version.
    /// Empty only when both versions run somewhere already.
    address: String,
    /// The pages to compare, such as / and /settings. The first one is opened for a test.
    pages: Vec<String>,
    /// Only when the version before the change runs somewhere already, such as in a shared test environment: its address, such
    /// as https://test.shop.example. Offleash opens it there, and starts nothing for it. Never the one that customers use.
    deployed_before: Option<String>,
    /// The same for the version with the change, such as one that the pipeline made for a pull request.
    deployed_now: Option<String>,
    /// What the team calls the deployed version before the change, such as Test or Staging. The user sees it in short titles.
    before_name: Option<String>,
    /// The same for the deployed version with the change.
    now_name: Option<String>,
    /// A page of the deployed app that answers with the commit it runs, such as /version.json, so the user sees how far it is
    /// from this branch. Leave out when there is none.
    commit_page: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct TestWebApp {
    /// The absolute path of the worktree.
    folder: PathBuf,
    /// The folder of the app, as get_web_app gives it. Leave out for the first app.
    app_folder: Option<String>,
}

#[derive(Clone, Copy, Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "snake_case")]
enum AskedVersions {
    Both,
    Before,
    Now,
}

impl From<AskedVersions> for Versions {
    fn from(asked: AskedVersions) -> Self {
        match asked {
            AskedVersions::Both => Self::Both,
            AskedVersions::Before => Self::Before,
            AskedVersions::Now => Self::Now,
        }
    }
}

/// Give only one of `text`, `gone` and `quiet`.
#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct WaitFor {
    /// Until this text is on the page.
    text: Option<String>,
    /// Until this text is not on the page any more, such as Loading.
    gone: Option<String>,
    /// Until nothing changes and nothing is loading.
    quiet: Option<bool>,
    /// How long at most, up to 20. Leave out for 15.
    seconds: Option<u64>,
}

impl WaitFor {
    fn read(self) -> Result<Waiting, String> {
        let until = match (self.text, self.gone, self.quiet.unwrap_or_default()) {
            (Some(text), None, false) if !text.trim().is_empty() => Until::Shows(text),
            (None, Some(text), false) if !text.trim().is_empty() => Until::IsGone(text),
            (None, None, true) => Until::IsQuiet,
            _ => {
                return Err(
                    "Wait for one thing: a `text`, a text that is `gone`, or `quiet`.".to_owned(),
                );
            }
        };
        let longest_seconds = self.seconds.unwrap_or(USUAL_WAIT_SECONDS);
        if !WAIT_SECONDS.contains(&longest_seconds) {
            let (least, most) = (WAIT_SECONDS.start(), WAIT_SECONDS.end());
            return Err(format!("Wait from {least} to {most} seconds."));
        }
        Ok(Waiting {
            until,
            longest_seconds,
        })
    }
}

fn read_looking(
    within: Option<String>,
    lists_elements: Option<bool>,
    wait_for: Option<WaitFor>,
) -> Result<Looking, String> {
    Ok(Looking {
        within,
        lists_elements: lists_elements.unwrap_or_default(),
        wait_for: wait_for.map(WaitFor::read).transpose()?,
    })
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct AskedLook {
    /// The absolute path of the worktree.
    folder: PathBuf,
    /// A CSS selector for the part of the page to read. Leave out for the whole page, or for the dialog that lies over it.
    within: Option<String>,
    /// Lists what can be clicked instead of the text, each with an id for use_pages.
    elements: Option<bool>,
    /// Leave out to give the page a moment to finish.
    wait_for: Option<WaitFor>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct AskedPages {
    /// The absolute path of the worktree.
    folder: PathBuf,
    /// The page to go to in both versions, such as /cart. Leave out for the first page, or to stay where they are.
    page: Option<String>,
    /// Which versions the user sees. Leave out to keep what is on screen.
    shown: Option<AskedVersions>,
    /// How wide the pages are, in pixels, such as 390 for a phone. Zero is as wide as there is room for.
    width: Option<usize>,
    /// Whether what the user does in one version is also done in the other one.
    same_in_both: Option<bool>,
    /// A CSS selector for the part to read, as in look_at_pages.
    within: Option<String>,
    /// Leave out to give the page a moment to finish.
    wait_for: Option<WaitFor>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "snake_case")]
enum What {
    Click,
    Hover,
    /// Chooses `text` from the list `on`.
    Choose,
    /// Types `text` key by key in what has the focus. Click on the field first. A new line presses enter.
    Type,
    /// Puts `text` in what has the focus in one go, such as a long text.
    Paste,
    /// Presses the key `text`, such as enter, ctrl-a or 2.
    Press,
    /// Scrolls `down` pixels, or up when it is below zero.
    Scroll,
    Back,
    Reload,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct UsePage {
    /// The absolute path of the worktree.
    folder: PathBuf,
    /// What to do.
    what: What,
    /// The text or the label of the button, link or field, that with its role such as `button "Search"`, its id such as @1k3f9, or a
    /// CSS selector.
    on: Option<String>,
    text: Option<String>,
    down: Option<f32>,
    /// In which versions. Leave out for both.
    versions: Option<AskedVersions>,
    /// A CSS selector for the part to read after it, as in look_at_pages. It doesn't change where `on` is searched.
    within: Option<String>,
    /// Leave out to give the page a moment to finish.
    wait_for: Option<WaitFor>,
}

impl UsePage {
    fn action(&self) -> Result<Action, String> {
        let on = || self.on.clone().ok_or("Tell what to do it on, with `on`.");
        let text = || self.text.clone().ok_or("Give the `text` for it.");
        Ok(match self.what {
            What::Click => Action::Click { on: on()? },
            What::Hover => Action::Hover { on: on()? },
            What::Choose => Action::Choose {
                on: on()?,
                option: text()?,
            },
            What::Type => Action::Type(text()?),
            What::Paste => Action::Paste(text()?),
            What::Press => Action::Press(text()?),
            What::Scroll => Action::Scroll(self.down.ok_or("Tell how far, with `down`.")?),
            What::Back => Action::Back,
            What::Reload => Action::Reload,
        })
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PictureOfPages {
    /// The absolute path of the worktree.
    folder: PathBuf,
    /// Also what is further down than the screen.
    whole_page: Option<bool>,
    /// Only one part of the page. Name it as `on` in use_pages: its text, its id or a CSS selector.
    of: Option<String>,
    /// Which versions. One alone is easier to read. Leave out for both beside each other.
    versions: Option<AskedVersions>,
}

#[tool_router(router = pages_router, vis = "pub(super)")]
impl OffleashTools {
    #[tool(
        description = "Tells how Offleash runs the web app of this repository, to show its pages before and after a change. Of the environment it only gives the names. Also tells whether a setup that you proposed still waits for the user."
    )]
    fn get_web_app(&self, Parameters(asked): Parameters<InFolder>) -> Result<String, String> {
        let (repository, apps) = self.web_apps_of(&asked.folder)?;
        let requests = PageRequests::open(&self.data_folder).map_err(as_text)?;
        let proposals = requests.proposals().map_err(as_text)?;
        let waiting = proposals.iter().filter(|app| app.repository == repository);
        let waiting: Vec<&str> = waiting
            .map(|app| match app.folder.as_str() {
                "" => "the app at the top of the repository",
                folder => folder,
            })
            .collect();
        let shown: Vec<_> = apps.iter().map(without_values).collect();
        let shown = json!({ "apps": shown, "proposals_that_wait_for_the_user": waiting });
        serde_json::to_string_pretty(&shown).map_err(as_text)
    }

    #[tool(
        description = "Fills in how to run the web app of this repository, for the user to approve. Find it out from the repository first: its package.json, lock file, workspaces and readme. Nothing is saved or runs until the user says yes in Offleash."
    )]
    async fn propose_web_app(
        &self,
        Parameters(asked): Parameters<ProposeWebApp>,
    ) -> Result<String, String> {
        let worktree = find_key(&asked.folder)?;
        let (repository, apps) = self.web_apps_of(&asked.folder)?;
        let app_folder = asked.app_folder.replace('\\', "/");
        let proposed = WebApp {
            repository,
            folder: app_folder.trim_matches('/').to_owned(),
            install: asked.install,
            install_when_changed: asked.install_when_changed,
            build: asked.build.unwrap_or_default(),
            build_when_changed: asked.build_when_changed.unwrap_or_default(),
            built_folders: asked.built_folders.unwrap_or_default(),
            start: asked.start,
            environment: asked.environment.unwrap_or_default(),
            address: asked.address,
            pages: asked.pages,
            deployed: DeployedApp {
                before: asked.deployed_before.unwrap_or_default(),
                now: asked.deployed_now.unwrap_or_default(),
                before_name: asked.before_name.unwrap_or_default(),
                now_name: asked.now_name.unwrap_or_default(),
                commit_page: asked.commit_page.unwrap_or_default(),
            },
            browser: String::new(),
        };
        refuse_hidden_letters(&proposed)?;
        let own = apps.iter().find(|app| app.folder == proposed.folder);
        check(&with_own_values(proposed.clone(), own)).map_err(|mistakes| {
            let texts = mistakes.iter().map(|mistake| format!("{mistake}."));
            texts.collect::<Vec<_>>().join(" ")
        })?;
        PageRequests::open(&self.data_folder)
            .and_then(|requests| requests.propose(&proposed))
            .map_err(as_text)?;
        let answer = self.ask_pages(&worktree, PageRequest::ShowProposal).await?;
        Ok(format!(
            "{answer} They decide whether to save it. Until then nothing runs. get_web_app tells what they chose."
        ))
    }

    #[tool(
        description = "Runs the web app of this repository as the user set it up: installs, builds and starts it unless it is deployed, and opens its first page. Tells which step failed, with what the programs said."
    )]
    async fn test_web_app(
        &self,
        Parameters(asked): Parameters<TestWebApp>,
    ) -> Result<String, String> {
        let (_, apps) = self.web_apps_of(&asked.folder)?;
        let wanted = asked.app_folder.as_deref();
        let app = apps
            .iter()
            .find(|app| wanted.is_none_or(|folder| app.folder == folder))
            .ok_or("There is no such app. Propose one, and let the user save it.")?;
        let test = PageRequest::Test(app.folder.clone());
        self.ask_pages(&find_key(&asked.folder)?, test).await
    }

    #[tool(
        description = "Shows the user the pages of the web app in Offleash, as they were before the change beside how they are now. Starts the app when needed. A version can also be deployed: then others use it too, and the answer says so. Use it again to go to another page, or to change how the pages are shown. Gives back the text on both pages when they are ready, as look_at_pages does."
    )]
    async fn open_pages(
        &self,
        Parameters(asked): Parameters<AskedPages>,
    ) -> Result<String, String> {
        // Another site has nothing to do with the change.
        if asked
            .page
            .as_ref()
            .is_some_and(|page| !page.starts_with('/'))
        {
            return Err("A page starts with a slash, such as /cart.".to_owned());
        }
        let is_wrong = |width: &usize| *width != 0 && !WIDTHS.contains(width);
        if asked.width.is_some_and(|width| is_wrong(&width)) {
            let (least, most) = (WIDTHS.start(), WIDTHS.end());
            return Err(format!(
                "The width is from {least} to {most} pixels, or zero."
            ));
        }
        let wanted = WantedPages {
            page: asked.page,
            shown: asked.shown.map(Versions::from),
            width: asked.width,
            does_same: asked.same_in_both,
        };
        let open = PageRequest::Open(wanted, read_looking(asked.within, None, asked.wait_for)?);
        self.ask_pages(&find_key(&asked.folder)?, open).await
    }

    #[tool(
        description = "Tells what is on the pages that are open in Offleash, with what is filled in and which buttons are disabled, or how far the app is while it starts. When a dialog lies over a page, only the dialog. With `elements`, everything that can be clicked, with an id for each."
    )]
    async fn look_at_pages(
        &self,
        Parameters(asked): Parameters<AskedLook>,
    ) -> Result<String, String> {
        let looking = read_looking(asked.within, asked.elements, asked.wait_for)?;
        self.ask_pages(&find_key(&asked.folder)?, PageRequest::Look(looking))
            .await
    }

    #[tool(
        description = "Uses the pages that are open in Offleash, in both versions at once: clicks, types, chooses or scrolls. The user sees it happen. In a deployed version, the user has to allow clicking and typing first. Waits until the pages are ready, and gives back what changed on them. When more than one thing has the name, the answer lists them with their ids."
    )]
    async fn use_pages(&self, Parameters(asked): Parameters<UsePage>) -> Result<String, String> {
        let versions = asked.versions.map_or(Versions::Both, Versions::from);
        let action = asked.action()?;
        let looking = read_looking(asked.within, None, asked.wait_for)?;
        let act = PageRequest::Act(versions, action, looking);
        self.ask_pages(&find_key(&asked.folder)?, act).await
    }

    #[tool(
        description = "Takes a picture of the pages that are open in Offleash, with before and now beside each other, or of one version or one part of the page. Gives back the picture and its file."
    )]
    async fn take_picture_of_pages(
        &self,
        Parameters(asked): Parameters<PictureOfPages>,
    ) -> Result<CallToolResult, String> {
        let picture = PageRequest::TakePicture(WantedPicture {
            versions: asked.versions.map_or(Versions::Both, Versions::from),
            is_whole: asked.whole_page.unwrap_or_default(),
            of: asked.of,
        });
        let answer = self.ask_window(&find_key(&asked.folder)?, picture).await?;
        Ok(show_answer(answer))
    }

    #[tool(description = "Closes the pages that are open in Offleash. The review stays open.")]
    async fn close_pages(&self, Parameters(asked): Parameters<InFolder>) -> Result<String, String> {
        self.ask_pages(&find_key(&asked.folder)?, PageRequest::Close)
            .await
    }
}

/// The agent sees the picture right away, unless it is too large to send.
fn show_answer(answer: Answer) -> CallToolResult {
    let picture = answer.picture.and_then(|file| fs::read(file).ok());
    let picture = picture.filter(|picture| picture.len() <= LARGEST_PICTURE);
    let picture = picture.map(|picture| ContentBlock::image(STANDARD.encode(picture), "image/png"));
    let mut shown = vec![ContentBlock::text(answer.text)];
    shown.extend(picture);
    CallToolResult::success(shown)
}

/// The user has to see exactly what they say yes to. Such letters can hide a part of a command, or turn it around.
fn refuse_hidden_letters(app: &WebApp) -> Result<(), String> {
    let is_hidden = |letter: char| {
        letter.is_control()
            || matches!(
                letter,
                '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180b}'..='\u{180f}'
            )
            || matches!(letter, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
            || matches!(
                letter,
                '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
            )
            || matches!(letter, '\u{e0000}'..='\u{e0fff}')
    };
    let DeployedApp {
        before,
        now,
        before_name,
        now_name,
        commit_page,
    } = &app.deployed;
    let written = [
        &app.folder,
        &app.address,
        before,
        now,
        before_name,
        now_name,
        commit_page,
    ]
    .into_iter();
    let written = written
        .chain(&app.install)
        .chain(&app.install_when_changed)
        .chain(&app.build)
        .chain(&app.build_when_changed)
        .chain(&app.built_folders)
        .chain(&app.start)
        .chain(&app.pages)
        .chain(app.environment.keys())
        .chain(app.environment.values());
    match written.into_iter().find(|text| text.chars().any(is_hidden)) {
        Some(text) => Err(format!("{text:?} has letters that nobody can see.")),
        None => Ok(()),
    }
}

/// The names of the environment are enough to know what is filled in.
fn without_values(app: &WebApp) -> serde_json::Value {
    let mut shown = json!(app);
    let names: Vec<&String> = app.environment.keys().collect();
    shown["environment"] = json!(names);
    shown
}

impl OffleashTools {
    /// Those that the user saved for this repository, with its folder.
    fn web_apps_of(&self, folder: &Path) -> Result<(PathBuf, Vec<WebApp>), String> {
        let settings = SettingsFile::in_folder(&self.data_folder);
        let settings = settings.read().map_err(as_text)?;
        let apps = find_web_apps(folder, &settings.rendering.web).map_err(as_text)?;
        Ok((repository_of(folder).map_err(as_text)?, apps))
    }

    async fn ask_pages(
        &self,
        worktree: &WorktreeKey,
        request: PageRequest,
    ) -> Result<String, String> {
        Ok(self.ask_window(worktree, request).await?.text)
    }

    /// When it takes long, the answer tells how far it is.
    async fn ask_window(
        &self,
        worktree: &WorktreeKey,
        request: PageRequest,
    ) -> Result<Answer, String> {
        // With a mistake in them, the window doesn't answer either.
        SettingsFile::in_folder(&self.data_folder)
            .read()
            .map_err(as_text)?;
        let answer = self
            .ask_once(worktree, &request, LONGEST_WAIT_FOR_ANSWER)
            .await?;
        if let Some(answer) = answer {
            return Ok(answer);
        }
        let look = PageRequest::Look(Looking::default());
        let state = self
            .ask_once(worktree, &look, LONGEST_WAIT_FOR_STATE)
            .await?;
        let state = state.map_or(String::new(), |state| {
            format!(" This is how it is now.\n{}", state.text)
        });
        let text = format!(
            "Offleash is still busy with it, so don't do it again. Look again with look_at_pages.{state}"
        );
        Ok(Answer {
            text,
            picture: None,
        })
    }

    /// Opens the review first when that is needed, except to look at what isn't there or to close it. Null when it takes
    /// too long.
    async fn ask_once(
        &self,
        worktree: &WorktreeKey,
        request: &PageRequest,
        longest: Duration,
    ) -> Result<Option<Answer>, String> {
        let requests = PageRequests::open(&self.data_folder).map_err(as_text)?;
        // The tool can go on in another thread after a pause.
        let requests = Mutex::new(requests);
        let requests = || requests.lock().unwrap_or_else(PoisonError::into_inner);
        let needs_review = !matches!(request, PageRequest::Look(_) | PageRequest::Close);
        let asked = Self::wait_for_database(LONGEST_WAIT_FOR_DATABASE, || {
            requests().ask(worktree, request).map(Some)
        });
        let id = asked.await?.ok_or("the database gave no number")?;
        let is_taken = || {
            let is_taken = requests().is_taken(id)?;
            Ok(is_taken.then_some(()))
        };
        let mut taken = Self::wait_for_database(LONGEST_WAIT_FOR_TAKING, is_taken).await?;
        if taken.is_none() && needs_review {
            let review = WindowRequest {
                worktree: Some(worktree.folder().to_owned()),
                ..Default::default()
            };
            ask_for_window(&self.data_folder, &review, &self.start_window).map_err(as_text)?;
            taken = Self::wait_for_database(LONGEST_WAIT_FOR_OPENING, is_taken).await?;
        }
        if taken.is_none() {
            requests().forget(id).map_err(as_text)?;
            return Err("The review of this worktree is not open in Offleash.".to_owned());
        }
        let answer = Self::wait_for_database(longest, || requests().take_answer(id)).await?;
        if answer.is_none() {
            requests().forget(id).map_err(as_text)?;
        }
        Ok(answer)
    }

    /// The same as `wait`, and it tries again while another program is writing.
    async fn wait_for_database<T>(
        longest: Duration,
        mut look: impl FnMut() -> Result<Option<T>, DatabaseError>,
    ) -> Result<Option<T>, String> {
        let end = Instant::now() + longest;
        Self::wait(longest, || match look() {
            Err(error) if error.is_busy() && Instant::now() < end => Ok(None),
            found => found,
        })
        .await
    }

    /// Null when it takes too long.
    async fn wait<T, E: ToString>(
        longest: Duration,
        mut look: impl FnMut() -> Result<Option<T>, E>,
    ) -> Result<Option<T>, String> {
        let end = Instant::now() + longest;
        loop {
            if let Some(found) = look().map_err(as_text)? {
                return Ok(Some(found));
            }
            if Instant::now() >= end {
                return Ok(None);
            }
            tokio::time::sleep(PAUSE_BETWEEN_LOOKS).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_never_gets_a_value_of_the_environment() {
        let app = json!({
            "repository": "/shop", "folder": "", "install": [], "installWhenChanged": [], "start": ["npm"],
            "environment": { "API_KEY": "very-secret" }, "address": "http://localhost", "pages": ["/"],
        });
        let app: WebApp = serde_json::from_value(app).unwrap();

        let shown = without_values(&app).to_string();

        assert!(shown.contains("API_KEY"));
        assert!(!shown.contains("very-secret"));
        assert_eq!(app.hide_values("key: very-secret"), "key: …");
    }

    #[test]
    fn a_command_can_not_hide_a_part_of_itself() {
        let app = |start: &str| {
            let app = json!({
                "repository": "/shop", "folder": "", "install": [], "installWhenChanged": [], "start": [start],
                "environment": {}, "address": "http://localhost", "pages": ["/"],
            });
            serde_json::from_value::<WebApp>(app).unwrap()
        };
        assert!(refuse_hidden_letters(&app("npm")).is_ok());
        assert!(refuse_hidden_letters(&app("npm\nrm")).is_err());
        assert!(refuse_hidden_letters(&app("npm\u{202e}mr")).is_err());
        assert!(refuse_hidden_letters(&app("npm\u{e0072}")).is_err());
        let mut deployed = app("npm");
        deployed.deployed.now = "https://test\u{200b}.shop".to_owned();
        assert!(refuse_hidden_letters(&deployed).is_err());
        let mut named = app("npm");
        named.deployed.now_name = "Te\u{200b}st".to_owned();
        assert!(refuse_hidden_letters(&named).is_err());
    }
}
