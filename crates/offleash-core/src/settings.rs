mod desktop;
mod grouping;

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use thiserror::Error;

use crate::platform::without_path_mark;
use crate::screen_thread::expect_slow_work_allowed;
pub use crate::settings::desktop::{
    DesktopKind, DesktopSettings, OwnDesktopProgram, RunSettings, SmallestWindow,
};
pub use crate::settings::grouping::{
    DatabaseScripts, GroupNames, GroupSize, GroupingSettings, Likeness, MentionSettings,
    RepeatedEdits, TestSettings,
};

const DEFAULTS: &str = include_str!("../default-settings.json");
const FILE_NAME: &str = "settings.json";
const FOLDER_NAME: &str = "Offleash";
const FOLDER_VARIABLE: &str = "OFFLEASH_DATA";

#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("this PC has no folder for app data")]
    NoDataFolder,
    #[error("{0} could not be read or written: {1}")]
    File(PathBuf, #[source] io::Error),
    #[error("{0} has a mistake in it: {1}")]
    Invalid(PathBuf, #[source] serde_json::Error),
}

/// What is not in the user's own file comes from `default-settings.json`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Settings {
    pub repositories: Vec<PathBuf>,
    /// Tried in order when a repository doesn't say what its main branch is.
    pub base_branches: Vec<String>,
    /// Finds a ticket key in a branch name. The same key in two repositories is one ticket.
    #[serde(deserialize_with = "read_pattern")]
    pub ticket_pattern: Regex,
    /// Finds an issue number, in the first group. Every repository counts its own issues.
    #[serde(deserialize_with = "read_pattern")]
    pub issue_pattern: Regex,
    /// A worktree without changes for longer is hidden at first.
    pub active_days: u64,
    pub inbox_refresh_seconds: u64,
    /// How soon a change to a pull request shows.
    pub pull_request_refresh_seconds: u64,
    /// Of each repository, the last changed ones.
    pub most_pull_requests: usize,
    /// Which host an own server is, by the name of the server. The names of the hosts are in `pull_requests`.
    pub pull_request_hosts: HashMap<String, String>,
    /// Shown above an edit when the live view jumps to it.
    pub lines_above_edit: usize,
    /// Unchanged lines shown above and below a change.
    pub lines_around_change: usize,
    /// In a long piece of new code, stepping stops at a type or a method when it is at least this far on.
    pub lines_between_stops: usize,
    /// How much further the code can be unfolded.
    pub hidden_lines_around_change: usize,
    /// In bytes. A new file that is larger is shown without its content, until git knows it.
    pub largest_new_file: u64,
    pub lines_to_unfold: usize,
    /// More hits than this in a search are not shown.
    pub most_search_hits: usize,
    /// Of a search in all files. They are in one list.
    pub most_lines_found: usize,
    /// How soon the window notices what an AI tool did.
    pub refresh_milliseconds: u64,
    /// In characters. Claude Code doesn't show Claude a longer text from a hook in full.
    pub longest_hook_text: usize,
    /// Whether the old and new code are next to each other instead of below each other.
    pub side_by_side: bool,
    /// Whether lines that changed only in spaces are shown as unchanged.
    pub hide_spaces: bool,
    /// In a narrower window the file list is hidden at first.
    pub side_panel_from_width: u32,
    pub side_panel_width: u32,
    /// Of the code that opens under a line.
    pub opened_code_height: u32,
    /// At most, for the commits that open under a line.
    pub opened_commit_height: u32,
    /// How many changed lines of each easy to miss file the start page of a review shows.
    pub settings_lines_on_overview: usize,
    /// Lines that start like this are left out there, as long as there are others.
    pub comment_starts: Vec<String>,
    /// The latest ones are shown.
    pub commits_on_overview: usize,
    /// New, changed and gone types and methods, for each group.
    pub declarations_on_overview: usize,
    pub pictures_on_overview: usize,
    /// In characters. An AI tool has to write a shorter one.
    pub longest_summary: usize,
    /// Whether to offer to install Offleash, and a place in the start menu.
    pub offer_setup: bool,
    /// How many messages of Offleash can be read again.
    pub kept_messages: usize,
    pub updates: UpdateSettings,
    pub explanations: ExplanationSettings,
    pub notes: NoteSettings,
    pub file_list: FileListSettings,
    pub notifications: NotificationSettings,
    /// What opens a line of code outside Offleash.
    pub editor: EditorSettings,
    /// Where to tell about a problem. `{version}` and `{system}` are filled in.
    pub problem_link: String,
    /// Opens an AI session in its own program. `{session}` is filled in.
    pub session_link: String,
    /// Files nobody writes by hand. They come last and folded.
    #[serde(deserialize_with = "read_file_patterns")]
    pub generated_files: GlobSet,
    pub previews: PreviewSettings,
    pub rendering: RenderingSettings,
    pub file_kinds: FileKinds,
    pub grouping: GroupingSettings,
    pub history: HistorySettings,
    pub moved_code: MovedCodeSettings,
    pub watch: WatchSettings,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct EditorSettings {
    /// A name to find on `PATH`, or a full path.
    pub program: String,
    /// `{path}` and `{line}` are filled in.
    pub arguments: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UpdateSettings {
    /// Whether to look for a newer version at all.
    pub check: bool,
    pub every_hours: u64,
    /// Tells about the latest release, as the host of Offleash writes it.
    pub source: String,
}

/// When an agent that opens a review is asked to group, name and sum up its changes.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ExplanationSettings {
    pub ask: bool,
    /// With fewer files the code explains itself. Only counts files the agent has not put in a group yet.
    pub fewest_files: usize,
}

/// What the user asked to change before.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct NoteSettings {
    /// The most lines to show of what a pattern finds in a repository.
    pub most_found: usize,
    /// After the user said this often that code is fine, Offleash asks whether the pattern is right.
    pub fine_before_asking: usize,
    /// How many lines to keep around the change that an agent made for a comment.
    pub lines_around_fix: usize,
}

/// How the changed files beside a review look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct FileListSettings {
    /// Whether the files are in their folders. Otherwise the folder is behind the name.
    pub folders: bool,
    pub color_by: ColorBy,
}

/// What the colour in front of a changed file tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ColorBy {
    Nothing,
    /// Whether it is new, changed, renamed or deleted.
    Change,
    FileType,
    Repository,
}

/// What the system tells while the user works in another program.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct NotificationSettings {
    pub show: bool,
    /// An agent that stopped after less than this is not worth telling. Its answers to comments always are.
    pub shortest_work_seconds: u64,
}

/// How much of git's history is read, and when a file counts as one that usually changes along with another.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct HistorySettings {
    /// How many commits to look back.
    pub commits: usize,
    /// In files. A larger commit says nothing about what belongs together.
    pub largest_commit: usize,
    /// At least this often.
    pub times_together: usize,
    /// At least this part of the times the other file changed, where 1 is always.
    pub share_together: f64,
    /// Older commits of a line are not shown.
    pub most_line_commits: usize,
}

/// When removed code that was added somewhere else counts as moved.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct MovedCodeSettings {
    /// At least this many lines that are not empty.
    pub lines: usize,
    /// At least this many letters and digits in those lines.
    pub letters: usize,
    /// At most this many changed lines between two pieces that moved together.
    pub lines_between: usize,
    /// A line that was added in more places than this doesn't tell where code went.
    pub most_places: usize,
}

/// Files that show more than their changed lines.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PreviewSettings {
    /// Of a picture between the code. Smaller ones are not made larger.
    pub height: usize,
    /// Of a file with parts in parts, such as a scene.
    pub most_parts: usize,
    /// By the names in `previews.rs`.
    pub types: HashMap<String, PreviewedType>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PreviewedType {
    #[serde(deserialize_with = "read_file_patterns")]
    pub files: GlobSet,
    /// In bytes. A larger one is not read.
    pub largest_file: u64,
}

/// Pictures of files, made by other programs on this PC.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RenderingSettings {
    /// Only their files are opened with other programs. A repository can't put itself here.
    pub trusted_repositories: Vec<PathBuf>,
    /// Of a picture, in pixels.
    pub width: usize,
    pub height: usize,
    /// In the window. A picture keeps its shape.
    pub shown_height: usize,
    /// A program that takes longer is stopped.
    pub longest_seconds: u64,
    /// In bytes, of all files that are copied for one picture.
    pub largest_copy: u64,
    /// By name. The user can add others.
    pub renderers: BTreeMap<String, RendererSettings>,
    pub desktop: DesktopSettings,
    pub web: WebSettings,
}

/// For every program that runs on the code of the user.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub longest_seconds: u64,
    pub largest_copy: u64,
}

impl RenderingSettings {
    pub fn limits(&self) -> Limits {
        Limits {
            longest_seconds: self.longest_seconds,
            largest_copy: self.largest_copy,
        }
    }
}

/// What people call a browser, by the name of its program.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserName {
    pub program: String,
    pub name: String,
}

/// Pages of web apps, before and now. Both versions run at the same time.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WebSettings {
    /// Written like the programs of a renderer. The next one is used when one doesn't answer.
    pub browsers: Vec<String>,
    /// What people call each program.
    pub browser_names: Vec<BrowserName>,
    /// The one of `browsers` to use before the others. Empty for their own order.
    pub first_browser: String,
    /// Of a page, in pixels.
    pub width: usize,
    pub height: usize,
    /// How far down the old and the new page are compared.
    pub compared_height: usize,
    /// Of a picture on the start page of a review.
    pub shown_height: usize,
    /// Files that change how a page looks. Above them is a link to the pages.
    #[serde(deserialize_with = "read_file_patterns")]
    pub page_code: GlobSet,
    /// Files that a server for developing reads again by itself, or doesn't need. After a change in another one the app
    /// starts again, as soon as the user asks for the new code.
    #[serde(deserialize_with = "read_file_patterns")]
    pub no_restart_after_change: GlobSet,
    /// To choose from, for pages that the user can use.
    pub live_widths: Vec<PageWidth>,
    /// For a window, to sign in or to look at a page. `{address}`, `{profile}`, `{width}` and `{height}` are filled in. The
    /// browser has to open `{server}` when it is asked for `{site}`. An argument with `{server}` is left out for a version that
    /// runs somewhere already.
    pub window_arguments: Vec<String>,
    /// For pictures, and pages that the user can use. `{sharpness}` is how many pixels of the screen there are for each of the page. How
    /// Offleash talks to the browser is added to them.
    pub live_arguments: Vec<String>,
    /// Of a picture for others: how many pixels it has for each of the page. More when the screen has more.
    pub picture_sharpness: f32,
    /// In pixels. Browsers can't draw larger pictures, so a longer page is less sharp.
    pub longest_picture_side: usize,
    /// Until it has a page. Then the next browser is used.
    pub longest_browser_start_seconds: u64,
    pub longest_sign_in_seconds: u64,
    pub longest_install_seconds: u64,
    /// Of what the programs say, while the user waits for the pages.
    pub shown_log_lines: usize,
    /// In letters, of what an agent gets to read of a page.
    pub longest_page_text: usize,
    /// They stay when a copy is used again.
    pub kept_folders: Vec<String>,
    pub apps: Vec<WebApp>,
}

impl WebSettings {
    /// With the browser that this app needs.
    pub fn for_app(&self, app: &WebApp) -> Self {
        let mut settings = self.clone();
        if !app.browser.is_empty() {
            settings.first_browser = app.browser.clone();
        }
        settings
    }

    /// As they are tried.
    pub fn browsers_in_order(&self) -> Vec<String> {
        let first = self
            .browsers
            .iter()
            .filter(|one| **one == self.first_browser);
        let others = self
            .browsers
            .iter()
            .filter(|one| **one != self.first_browser);
        first.chain(others).cloned().collect()
    }
}

/// How wide a page can be, such as on a phone.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PageWidth {
    pub name: String,
    /// In pixels of the page.
    pub width: usize,
}

/// How to start the web app of a repository.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WebApp {
    pub repository: PathBuf,
    /// Of the app, from the top of the repository.
    pub folder: String,
    /// Empty when there is nothing to install.
    pub install: Vec<String>,
    /// Files in the folder of the app. Without a change in them, nothing is installed again.
    pub install_when_changed: Vec<String>,
    /// After installing, such as packages of the same repository that the app uses. Empty when there is nothing to build.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub build: Vec<String>,
    /// Patterns for files of the repository. Without a change in them, nothing is built again. Empty stands for all files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub build_when_changed: Vec<String>,
    /// The names of the folders it makes, such as `dist`. They stay when a copy is used again. Without any, it builds each
    /// time that the app is opened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub built_folders: Vec<String>,
    /// As in `browsers`, when this app needs another one than the others.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub browser: String,
    /// `{port}` is filled in.
    pub start: Vec<String>,
    /// Filled in like `start`. Files that git ignores are not copied, so what is in `.env` goes here.
    pub environment: BTreeMap<String, String>,
    /// How the app is normally opened, such as `http://localhost:5173`. Both versions have this address in the browser.
    pub address: String,
    /// Such as `/settings`.
    pub pages: Vec<String>,
    /// Versions that run somewhere already.
    #[serde(default, skip_serializing_if = "DeployedApp::is_nowhere")]
    pub deployed: DeployedApp,
}

/// Where an app runs already, such as in a shared test environment. Offleash doesn't start a version that has an address.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default, rename_all = "camelCase")]
pub struct DeployedApp {
    /// Such as `https://test.shop.example`. Empty for a version that Offleash starts.
    pub before: String,
    pub now: String,
    /// What the user calls it, such as `Test`. Can be empty.
    pub before_name: String,
    pub now_name: String,
    /// The page that has the commit it runs, such as `/version.json`. Empty when the app doesn't tell.
    pub commit_page: String,
}

impl DeployedApp {
    fn is_nowhere(&self) -> bool {
        *self == Self::default()
    }
}

/// A program that can make a picture of a file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RendererSettings {
    pub is_on: bool,
    /// The first one that is on this PC is used, unless `versions` tells which one. A name to find on `PATH`, or a path.
    /// `*` stands for any name in it, and `${ProgramFiles}` for that folder. In a folder, all programs are found that
    /// start with one of the names.
    pub programs: Vec<String>,
    /// How to find the version a project needs. Null when any version will do.
    #[serde(default)]
    pub versions: Option<VersionSettings>,
    #[serde(deserialize_with = "read_file_patterns")]
    pub files: GlobSet,
    pub copies: CopiedPart,
    /// Its window then never comes on screen, and never takes the keyboard from the user. Linux can't do that yet.
    #[serde(default)]
    pub opens_window: bool,
    /// A file in which it writes what is wrong with the code, filled in like the arguments, with `*` for any name. Null when
    /// it only says so.
    #[serde(default)]
    pub errors_in: Option<String>,
    /// Files the program doesn't get, such as scripts.
    #[serde(deserialize_with = "read_file_patterns")]
    pub leave_out: GlobSet,
    /// What to ask first after a file changed. Empty when there is nothing to prepare.
    pub prepare: Vec<String>,
    /// `{file}`, `{fileInProject}`, `{address}`, `{picture}`, `{work}`, `{emptyFolder}`, `{width}` and `{height}` are
    /// filled in.
    pub arguments: Vec<String>,
    /// Environment variables, filled in like the arguments. Such as another place for what the program saves.
    pub environment: BTreeMap<String, String>,
    /// How the user can try a file in both versions. Null when the program can only make a picture.
    #[serde(default)]
    pub live: Option<LiveSettings>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct VersionSettings {
    /// What makes the program tell its version.
    pub ask: Vec<String>,
    /// Where a project can have the version it needs. The first one that is there counts.
    pub written: Vec<WrittenVersion>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WrittenVersion {
    /// In the folder where the program starts. `*` stands for any name.
    pub file: String,
    /// The version comes after this text, on the same line.
    pub after: String,
    /// What a program that can open such a project also says about its version. Empty when each one can.
    pub answer_has: String,
}

/// How to run a program step by step, with a script in it that talks to Offleash. `live_programs.rs` tells what they say.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct LiveSettings {
    /// Filled in like those for a picture, and also `{stepsPerSecond}`. Without `{picture}`.
    pub arguments: Vec<String>,
    /// What the copy gets besides the files of the repository, such as the script.
    pub added_files: Vec<AddedFile>,
    pub steps_per_second: NonZeroU32,
    /// A program that takes longer for one step is stopped.
    pub longest_step_seconds: u64,
    pub shown_log_lines: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AddedFile {
    /// Filled in like the arguments.
    pub from: String,
    /// In the folder where the program starts. It is added at the end of a file that is there already.
    pub to: String,
}

/// What a program needs besides the file.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CopiedPart {
    /// The folder of the file.
    Folder,
    Repository,
    /// The whole repository, because a project can use code beside it. The program starts in the closest folder above the
    /// file that has a file with this name.
    RepositoryWithProject(String),
}

/// Patterns that tell what files without code are for. What fits none of them is a settings file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct FileKinds {
    #[serde(deserialize_with = "read_file_patterns")]
    pub translations: GlobSet,
    #[serde(deserialize_with = "read_file_patterns")]
    pub docs: GlobSet,
    /// Belongs next to code, such as database scripts, style sheets, and code in a language the index can't read.
    #[serde(deserialize_with = "read_file_patterns")]
    pub beside_code: GlobSet,
    /// Changes to a database, which can't be undone by going back to the old code.
    #[serde(deserialize_with = "read_file_patterns")]
    pub migrations: GlobSet,
    /// Every other file counts as code, because nobody should miss that.
    #[serde(deserialize_with = "read_file_patterns")]
    pub settings: GlobSet,
    /// Top folders with what the user sees, which are read before the rest.
    #[serde(deserialize_with = "read_file_patterns")]
    pub screen_folders: GlobSet,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WatchSettings {
    /// How long there must be no edits before they are shown.
    pub quiet_milliseconds: u64,
    /// Edits that keep coming are shown after this long anyway.
    pub longest_wait_milliseconds: u64,
    /// How often to look for a commit, another branch or a deleted worktree.
    pub check_milliseconds: u64,
}

/// A program that is Offleash itself would use the same data folder as this one, when it was started with another one.
pub(crate) fn without_data_folder(command: &mut Command, environment: &BTreeMap<String, String>) {
    if !environment.contains_key(FOLDER_VARIABLE) {
        command.env_remove(FOLDER_VARIABLE);
    }
}

/// `OFFLEASH_DATA` points to another data folder, for trying things out.
pub fn find_data_folder() -> Result<PathBuf, SettingsError> {
    match env::var_os(FOLDER_VARIABLE) {
        Some(folder) => Ok(PathBuf::from(folder)),
        None => dirs::data_dir()
            .map(|folder| folder.join(FOLDER_NAME))
            .ok_or(SettingsError::NoDataFolder),
    }
}

/// The settings file in the app's own data folder.
#[derive(Clone)]
pub struct SettingsFile(PathBuf);

impl SettingsFile {
    pub fn find() -> Result<Self, SettingsError> {
        Ok(Self::in_folder(&find_data_folder()?))
    }

    pub fn in_folder(folder: &Path) -> Self {
        Self(folder.join(FILE_NAME))
    }

    pub fn read(&self) -> Result<Settings, SettingsError> {
        let values = merge(read_defaults(), self.read_own_values()?);
        serde_json::from_value(Value::Object(values)).map_err(|error| self.invalid(error))
    }

    /// The settings of Offleash itself when the user's file has a mistake. For work that must go on; the window tells
    /// about the mistake.
    pub fn read_or_defaults(&self) -> Settings {
        self.read().unwrap_or_else(|_| {
            serde_json::from_value(Value::Object(read_defaults()))
                .expect("the default settings are valid")
        })
    }

    /// Keeps everything else in the file as the user wrote it.
    pub fn add_repository(&self, repository: &Path) -> Result<Settings, SettingsError> {
        let _lock = self.lock()?;
        let mut repositories = self.read()?.repositories;
        if !repositories.iter().any(|known| known == repository) {
            repositories.push(repository.to_owned());
        }
        self.save_repositories(&repositories)?;
        self.read()
    }

    /// Only takes it out of the list. The repository itself stays as it is.
    pub fn remove_repository(&self, repository: &Path) -> Result<(), SettingsError> {
        let _lock = self.lock()?;
        let mut repositories = self.read()?.repositories;
        repositories.retain(|known| known != repository);
        self.save_repositories(&repositories)
    }

    fn save_repositories(&self, repositories: &[PathBuf]) -> Result<(), SettingsError> {
        let listed = serde_json::to_value(repositories).map_err(|error| self.invalid(error))?;
        self.write_one("repositories", listed)
    }

    pub fn trust_repository(&self, repository: &Path) -> Result<(), SettingsError> {
        let _lock = self.lock()?;
        let mut trusted = self.read()?.rendering.trusted_repositories;
        let repository = without_path_mark(&repository.to_string_lossy()).into();
        if trusted.contains(&repository) {
            return Ok(());
        }
        trusted.push(repository);
        self.write_in("rendering", "trustedRepositories", json!(trusted))
    }

    /// Its files are only opened again after a new question.
    pub fn stop_trusting(&self, repository: &Path) -> Result<(), SettingsError> {
        let _lock = self.lock()?;
        let mut trusted = self.read()?.rendering.trusted_repositories;
        trusted.retain(|known| known != repository);
        self.write_in("rendering", "trustedRepositories", json!(trusted))
    }

    pub fn set_side_by_side(&self, is_on: bool) -> Result<(), SettingsError> {
        self.save("sideBySide", Value::Bool(is_on))
    }

    pub fn set_hide_spaces(&self, is_on: bool) -> Result<(), SettingsError> {
        self.save("hideSpaces", Value::Bool(is_on))
    }

    pub fn set_file_list(&self, list: FileListSettings) -> Result<(), SettingsError> {
        let _lock = self.lock()?;
        self.write_in("fileList", "folders", Value::Bool(list.folders))?;
        self.write_in("fileList", "colorBy", json!(list.color_by))
    }

    pub fn set_check_for_updates(&self, is_on: bool) -> Result<(), SettingsError> {
        self.save_in("updates", "check", Value::Bool(is_on))
    }

    pub fn set_show_notifications(&self, is_on: bool) -> Result<(), SettingsError> {
        self.save_in("notifications", "show", Value::Bool(is_on))
    }

    pub fn set_ask_for_explanations(&self, is_on: bool) -> Result<(), SettingsError> {
        self.save_in("explanations", "ask", Value::Bool(is_on))
    }

    pub fn set_fewest_files_to_explain(&self, files: u64) -> Result<(), SettingsError> {
        self.save_in("explanations", "fewestFiles", json!(files))
    }

    pub fn set_shortest_work_to_tell(&self, seconds: u64) -> Result<(), SettingsError> {
        self.save_in("notifications", "shortestWorkSeconds", json!(seconds))
    }

    pub fn set_active_days(&self, days: u64) -> Result<(), SettingsError> {
        self.save("activeDays", json!(days))
    }

    pub fn set_base_branches(&self, branches: &[String]) -> Result<(), SettingsError> {
        self.save("baseBranches", json!(branches))
    }

    pub fn set_editor(&self, editor: &EditorSettings) -> Result<(), SettingsError> {
        let _lock = self.lock()?;
        self.write_in("editor", "program", json!(editor.program))?;
        self.write_in("editor", "arguments", json!(editor.arguments))
    }

    /// As in `browsers`, or empty for their own order.
    pub fn set_first_browser(&self, browser: &str) -> Result<(), SettingsError> {
        let _lock = self.lock()?;
        self.write_in_web("firstBrowser", json!(browser))
    }

    /// Takes the place of the app at `replaced`, or comes after the others. There is one for each folder.
    pub fn save_web_app(
        &self,
        app: &WebApp,
        replaced: Option<(&Path, &str)>,
    ) -> Result<(), SettingsError> {
        let _lock = self.lock()?;
        let mut apps = self.read()?.rendering.web.apps;
        let is_at =
            |one: &WebApp, place: (&Path, &str)| one.repository == place.0 && one.folder == place.1;
        let own_place = (app.repository.as_path(), app.folder.as_str());
        let place = replaced.unwrap_or(own_place);
        let at = apps.iter().position(|one| is_at(one, place));
        // It can have moved to the place of another one.
        apps.retain(|one| !is_at(one, place) && !is_at(one, own_place));
        apps.insert(at.unwrap_or(apps.len()).min(apps.len()), app.clone());
        self.write_in_web("apps", json!(apps))
    }

    pub fn remove_web_app(&self, repository: &Path, folder: &str) -> Result<(), SettingsError> {
        let _lock = self.lock()?;
        let mut apps = self.read()?.rendering.web.apps;
        apps.retain(|app| app.repository != repository || app.folder != folder);
        self.write_in_web("apps", json!(apps))
    }

    /// Makes an empty one when there is none yet, so an editor has something to open.
    pub fn make_file(&self) -> Result<&Path, SettingsError> {
        let _lock = self.lock()?;
        if !self.0.exists() {
            self.write(&Map::new())?;
        }
        Ok(&self.0)
    }

    pub fn set_offer_setup(&self, is_on: bool) -> Result<(), SettingsError> {
        self.save("offerSetup", Value::Bool(is_on))
    }

    fn save(&self, name: &str, value: Value) -> Result<(), SettingsError> {
        let _lock = self.lock()?;
        self.write_one(name, value)
    }

    /// The other settings of the group stay as they are.
    fn save_in(&self, group: &str, name: &str, value: Value) -> Result<(), SettingsError> {
        let _lock = self.lock()?;
        self.write_in(group, name, value)
    }

    /// Only while it is locked.
    fn write_in(&self, group: &str, name: &str, value: Value) -> Result<(), SettingsError> {
        // A mistake in the file is told about, and stays as the user wrote it.
        self.read()?;
        let mut own_values = self.read_own_values()?;
        let own_group = own_values.entry(group).or_insert_with(|| json!({}));
        own_group[name] = value;
        self.write(&own_values)
    }

    /// Only while it is locked. The rest of what the user set for pages stays.
    fn write_in_web(&self, name: &str, value: Value) -> Result<(), SettingsError> {
        self.read()?;
        let own_values = Value::Object(self.read_own_values()?);
        let mut web = own_values["rendering"]["web"].clone();
        web[name] = value;
        self.write_in("rendering", "web", web)
    }

    /// The window and an AI tool can both change a setting. Without this, one of the two could be lost.
    fn lock(&self) -> Result<File, SettingsError> {
        expect_slow_work_allowed();
        let open = || {
            self.0.parent().map_or(Ok(()), fs::create_dir_all)?;
            let lock = File::create(self.0.with_extension("lock"))?;
            lock.lock()?;
            Ok(lock)
        };
        open().map_err(|error| self.not_usable(error))
    }

    /// Only while it is locked.
    fn write_one(&self, name: &str, value: Value) -> Result<(), SettingsError> {
        let mut own_values = self.read_own_values()?;
        own_values.insert(name.to_owned(), value);
        self.write(&own_values)
    }

    fn read_own_values(&self) -> Result<Map<String, Value>, SettingsError> {
        expect_slow_work_allowed();
        match fs::read_to_string(&self.0) {
            // Some editors on Windows put an invisible mark in front.
            Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|error| self.invalid(error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Map::new()),
            Err(error) => Err(self.not_usable(error)),
        }
    }

    fn write(&self, values: &Map<String, Value>) -> Result<(), SettingsError> {
        let text = serde_json::to_string_pretty(values).map_err(|error| self.invalid(error))?;
        // Written beside it first, so a crash never leaves half a file.
        let unfinished = self.0.with_extension("json.new");
        fs::write(&unfinished, text + "\n")
            .and_then(|()| fs::rename(&unfinished, &self.0))
            .map_err(|error| self.not_usable(error))
    }

    fn invalid(&self, error: serde_json::Error) -> SettingsError {
        SettingsError::Invalid(self.0.clone(), error)
    }

    fn not_usable(&self, error: io::Error) -> SettingsError {
        SettingsError::File(self.0.clone(), error)
    }
}

/// A group of settings keeps its other defaults when the user's file has only some of them.
fn merge(mut defaults: Map<String, Value>, own: Map<String, Value>) -> Map<String, Value> {
    for (name, value) in own {
        let merged = match (defaults.remove(&name), value) {
            (Some(Value::Object(defaults)), Value::Object(own)) => {
                Value::Object(merge(defaults, own))
            }
            (_, value) => value,
        };
        defaults.insert(name, merged);
    }
    defaults
}

fn read_defaults() -> Map<String, Value> {
    serde_json::from_str(DEFAULTS).expect("the default settings are valid")
}

fn read_pattern<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Regex, D::Error> {
    let pattern = String::deserialize(deserializer)?;
    Regex::new(&pattern).map_err(serde::de::Error::custom)
}

/// A pattern without a slash is about the file name, in any folder.
/// `locales` is also for a folder that is called `Locales`.
fn read_file_patterns<'de, D: Deserializer<'de>>(deserializer: D) -> Result<GlobSet, D::Error> {
    read_globs(deserializer, true)
}

/// Capitals count, or `*Test.java` would be for `Latest.java` too.
pub(crate) fn read_exact_file_patterns<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<GlobSet, D::Error> {
    read_globs(deserializer, false)
}

fn read_globs<'de, D: Deserializer<'de>>(
    deserializer: D,
    ignores_case: bool,
) -> Result<GlobSet, D::Error> {
    let patterns = Vec::<String>::deserialize(deserializer)?;
    make_globs(&patterns, ignores_case).map_err(serde::de::Error::custom)
}

/// The same for patterns that are saved as the user wrote them.
pub(crate) fn make_file_patterns(patterns: &[String]) -> Result<GlobSet, globset::Error> {
    make_globs(patterns, true)
}

fn make_globs(patterns: &[String], ignores_case: bool) -> Result<GlobSet, globset::Error> {
    let mut all = GlobSetBuilder::new();
    for pattern in patterns {
        let full_pattern = if pattern.contains('/') {
            pattern.clone()
        } else {
            format!("**/{pattern}")
        };
        let glob = GlobBuilder::new(&full_pattern)
            .case_insensitive(ignores_case)
            .build()?;
        all.add(glob);
    }
    all.build()
}
