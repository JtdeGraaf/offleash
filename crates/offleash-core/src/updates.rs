//! Finds a newer Offleash on GitHub. It sends nothing about the user or their code.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use semver::Version;
use serde::Deserialize;
use thiserror::Error;

use crate::platform::release_file;
use crate::program::{ProgramError, find_system_program, hidden_command, take_answer_within};

/// Every PC has it, also Windows.
const DOWNLOADER: &str = "curl";
const LONGEST_CHECK: Duration = Duration::from_secs(60);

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
}

/// A version that is newer than this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// Tells what is new.
    pub page: String,
}

pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo only builds with a valid version")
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
    let is_for_this_system = latest.assets.iter().any(|file| file.name == name);
    Ok(is_for_this_system.then_some(Release {
        version: latest.tag_name,
        page: latest.html_url,
    }))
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

#[derive(Deserialize)]
struct ReleasedFile {
    name: String,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn latest(version: &str, file: &str) -> Vec<u8> {
        let file = json!({ "name": file });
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
}
