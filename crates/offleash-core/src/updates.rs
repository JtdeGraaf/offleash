//! Finds a newer Offleash on GitHub, and puts it in the place of this one. It sends nothing about the user or their code.

pub(crate) mod skill;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use std::{env, fs, io};

use semver::Version;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use thiserror::Error;

use crate::installation::Installation;
use crate::platform::{file_names, release_file};
use crate::program::{ProgramError, find_system_program, hidden_command, take_answer_within};
use crate::updates::skill::update_skill;

/// Every PC has these two, also Windows.
const DOWNLOADER: &str = "curl";
const UNPACKER: &str = "tar";
const LONGEST_CHECK: Duration = Duration::from_secs(60);
const LONGEST_INSTALL_STEP: Duration = Duration::from_secs(15 * 60);
/// Beside the program, because a file only moves in one go on the same drive.
const WORK_FOLDER: &str = "offleash-update";
pub(crate) const PROGRAM: &str = "offleash";
const HOOKS_FILE: &str = "hooks.json";
/// The hooks that came with this version. `scripts/package.sh` makes `hooks.json` from them in the same way.
const HOOKS: &str = include_str!("../../../.claude/settings.json");
const HOOK_FOLDERS: [&str; 2] = [".cargo/bin/offleash", ".offleash/offleash"];

#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("{0} is not on this PC")]
    ProgramNotFound(&'static str),
    #[error("{0} could not be started: {1}")]
    NotStarted(String, #[source] io::Error),
    #[error("{0} failed: {1}")]
    Failed(String, String),
    #[error("{0} was not done in {1} seconds")]
    NoAnswer(String, u64),
    #[error("GitHub answered something unexpected: {0}")]
    NotUnderstood(#[from] serde_json::Error),
    #[error("the downloaded file is not the one that was released")]
    WrongFile,
    #[error("the new version does not work on this PC: {0}")]
    DoesNotWork(String),
    #[error("the files could not be replaced: {0}")]
    Files(#[from] io::Error),
}

/// A version that is newer than this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// Tells what is new.
    pub page: String,
    file: ReleasedFile,
}

/// What is left for the user to do after an update.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeftToDo {
    /// The skill was not the one that came with this version, so it stayed as it is.
    pub skill: bool,
    /// The new version comes with other hooks.
    pub hooks: bool,
}

pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo only builds with a valid version")
}

/// Fills in the version and whether this is Windows or Linux, and nothing about the user.
pub fn fill_in_problem_link(problem_link: &str) -> String {
    problem_link
        .replace("{version}", &current_version().to_string())
        .replace("{system}", env::consts::OS)
}

/// Null when `current` is the newest one for this system.
pub fn find_newer(source: &str, current: &Version) -> Result<Option<Release>, UpdateError> {
    let arguments = ["--proto-redir", "=https", "-sSfL", source];
    let answer = run_system_program(DOWNLOADER, arguments, LONGEST_CHECK)?;
    Ok(read_newer(&answer, current)?)
}

fn read_newer(answer: &[u8], current: &Version) -> Result<Option<Release>, serde_json::Error> {
    let latest: LatestRelease = serde_json::from_slice(answer)?;
    if latest.tag_name <= *current {
        return Ok(None);
    }
    let name = release_file(&latest.tag_name.to_string());
    let file = latest.assets.into_iter().find(|file| file.name == name);
    Ok(file.map(|file| Release {
        version: latest.tag_name,
        page: latest.html_url,
        file,
    }))
}

/// Replaces the program. The old one stays when anything goes wrong, and programs that run keep running.
pub fn install(release: &Release, installation: &Installation) -> Result<LeftToDo, UpdateError> {
    let folder = installation.program.with_file_name(WORK_FOLDER);
    remove_folder(&folder)?;
    fs::create_dir_all(&folder)?;
    let installed = install_from(&folder, release, installation);
    // What stays behind is removed by the next update.
    let _ = remove_folder(&folder);
    installed
}

fn install_from(
    folder: &Path,
    release: &Release,
    installation: &Installation,
) -> Result<LeftToDo, UpdateError> {
    let archive = folder.join(&release.file.name);
    download(&release.file, &archive)?;
    let arguments = [
        OsStr::new("-xf"),
        archive.as_ref(),
        "-C".as_ref(),
        folder.as_ref(),
    ];
    run_system_program(UNPACKER, arguments, LONGEST_INSTALL_STEP)?;

    let unpacked = find_unpacked(folder)?;
    let program = unpacked.join(&file_names(PROGRAM)[0]);
    check_program(&program, &release.version)?;
    let hooks = has_other_hooks(&fs::read_to_string(unpacked.join(HOOKS_FILE))?)?;

    replace_program(&installation.program, &program)?;
    let new_skill = unpacked.join("skills").join("offleash-pr");
    let is_skill_done = update_skill(&installation.skill, &new_skill).unwrap_or(false);
    Ok(LeftToDo {
        skill: !is_skill_done,
        hooks,
    })
}

fn download(file: &ReleasedFile, to: &Path) -> Result<(), UpdateError> {
    let arguments = [
        "--proto-redir".as_ref(),
        "=https".as_ref(),
        "-sSfL".as_ref(),
        "-o".as_ref(),
        to.as_os_str(),
        OsStr::new(&file.browser_download_url),
    ];
    run_system_program(DOWNLOADER, arguments, LONGEST_INSTALL_STEP)?;
    let hash = Sha256::digest(fs::read(to)?);
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    if file.digest != format!("sha256:{hash}") {
        return Err(UpdateError::WrongFile);
    }
    Ok(())
}

/// The archive has one folder with everything in it.
fn find_unpacked(folder: &Path) -> io::Result<PathBuf> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            return Ok(path);
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

/// Such as when the company of the user blocks new programs.
fn check_program(program: &Path, version: &Version) -> Result<(), UpdateError> {
    let not_working = |error: UpdateError| UpdateError::DoesNotWork(error.to_string());
    let answer = run(program, ["version"], LONGEST_CHECK).map_err(not_working)?;
    let answer = String::from_utf8_lossy(&answer);
    if answer.trim() != version.to_string() {
        return Err(UpdateError::DoesNotWork(answer.trim().to_owned()));
    }
    Ok(())
}

fn has_other_hooks(new_file: &str) -> Result<bool, serde_json::Error> {
    let new: Value = serde_json::from_str(new_file)?;
    Ok(own_hooks()? != new["hooks"])
}

/// For a program in its own folder.
pub(crate) fn own_hooks() -> Result<Value, serde_json::Error> {
    let mut file: Value = serde_json::from_str(&HOOKS.replace(HOOK_FOLDERS[0], HOOK_FOLDERS[1]))?;
    Ok(file["hooks"].take())
}

/// Windows doesn't overwrite a program that runs, but it does give it another name.
pub(crate) fn replace_program(program: &Path, new: &Path) -> io::Result<()> {
    remove_old_programs(program);
    let old = (0..)
        .map(|number| program.with_file_name(format!("{}{number}", old_name(program))))
        .find(|old| !old.exists())
        .expect("there is always another number");
    fs::rename(program, &old)?;
    fs::rename(new, program).inspect_err(|_| {
        // Without this, there would be no program at all.
        let _ = fs::rename(&old, program);
    })
}

/// Of earlier updates. One that still runs stays until the next time.
pub fn remove_old_programs(program: &Path) {
    let old_name = old_name(program);
    let beside = program
        .parent()
        .and_then(|folder| fs::read_dir(folder).ok());
    for file in beside.into_iter().flatten().flatten() {
        if file.file_name().to_string_lossy().starts_with(&old_name) {
            let _ = fs::remove_file(file.path());
        }
    }
}

fn old_name(program: &Path) -> String {
    let name = program.file_name().unwrap_or_default();
    format!("{}.old", name.to_string_lossy())
}

fn remove_folder(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn run_system_program(
    name: &'static str,
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    longest_wait: Duration,
) -> Result<Vec<u8>, UpdateError> {
    let program = find_system_program(name).ok_or(UpdateError::ProgramNotFound(name))?;
    run(&program, arguments, longest_wait)
}

fn run(
    program: &Path,
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    longest_wait: Duration,
) -> Result<Vec<u8>, UpdateError> {
    let name = || {
        let name = program.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    let running = hidden_command(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| UpdateError::NotStarted(name(), error))?;
    take_answer_within(running, longest_wait).map_err(|error| match error {
        ProgramError::NotStarted(reason) => UpdateError::NotStarted(name(), reason),
        ProgramError::Failed(reason) => UpdateError::Failed(name(), reason),
        ProgramError::NoAnswer(seconds) => UpdateError::NoAnswer(name(), seconds),
    })
}

/// As GitHub writes it.
#[derive(Deserialize)]
struct LatestRelease {
    tag_name: Version,
    html_url: String,
    assets: Vec<ReleasedFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct ReleasedFile {
    name: String,
    browser_download_url: String,
    /// Such as `sha256:fac24c…`.
    digest: String,
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tempfile::TempDir;

    use super::*;

    fn latest(version: &str, file: &str) -> Vec<u8> {
        let file =
            json!({ "name": file, "browser_download_url": "https://a/b", "digest": "sha256:1" });
        json!({ "tag_name": version, "html_url": "https://a", "assets": [file] })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn only_a_newer_version_for_this_system_counts() {
        let current = Version::new(0, 9, 0);
        let find = |version: &str, file: &str| {
            let found = read_newer(&latest(version, file), &current).unwrap();
            found.map(|release| release.version.to_string())
        };

        let newer = find("0.10.0", &release_file("0.10.0"));
        assert_eq!(newer.as_deref(), Some("0.10.0"));
        assert_eq!(find("0.9.0", &release_file("0.9.0")), None);
        assert_eq!(find("0.8.9", &release_file("0.8.9")), None);
        assert_eq!(find("0.10.0", "offleash-0.10.0-another-system.zip"), None);
    }

    #[test]
    fn the_link_for_a_problem_tells_the_version_and_the_system() {
        let link = fill_in_problem_link("https://a/new?version={version}&system={system}");

        let version = env!("CARGO_PKG_VERSION");
        let system = env::consts::OS;
        assert_eq!(
            link,
            format!("https://a/new?version={version}&system={system}")
        );
    }

    #[test]
    fn hooks_only_count_as_other_ones_when_they_changed() {
        let packed = HOOKS.replace(HOOK_FOLDERS[0], HOOK_FOLDERS[1]);
        assert!(packed.contains(HOOK_FOLDERS[1]));

        assert!(!has_other_hooks(&packed).unwrap());
        assert!(has_other_hooks(&packed.replace("\"Stop\"", "\"Pause\"")).unwrap());
    }

    #[test]
    fn the_program_comes_back_when_the_new_one_can_not_take_its_place() {
        let folder = TempDir::new().unwrap();
        let program = folder.path().join("offleash");
        fs::write(&program, "old").unwrap();

        assert!(replace_program(&program, &folder.path().join("missing")).is_err());

        assert_eq!(fs::read_to_string(&program).unwrap(), "old");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
