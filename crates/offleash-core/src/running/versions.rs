//! Chooses which version of a program to use, when a project says which one it needs.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::fmt::{self, Display, Formatter};
use std::fs;
use std::iter::repeat;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use globset::Glob;

use crate::running::{RunningError, make_command, run};
use crate::settings::{VersionSettings, WrittenVersion};

const LONGEST_ANSWER: Duration = Duration::from_secs(10);

/// Such as 4.7 or 4.7.2.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProgramVersion(Vec<u32>);

/// Which version was used for a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsedVersion {
    /// What the user calls the program.
    pub name: String,
    pub needed: ProgramVersion,
    pub used: ProgramVersion,
}

pub struct Chosen {
    pub program: PathBuf,
    /// Null when the project or the program doesn't tell its version.
    pub version: Option<UsedVersion>,
}

impl ProgramVersion {
    /// The first one in a text. One number alone can be anything.
    fn find_in(text: &str) -> Option<Self> {
        let parts = text.split(|letter: char| !letter.is_ascii_digit() && letter != '.');
        let mut versions = parts.filter_map(|part| {
            let numbers = part.trim_matches('.').split('.').map(str::parse);
            let numbers: Vec<u32> = numbers.collect::<Result<_, _>>().ok()?;
            (numbers.len() > 1).then_some(Self(numbers))
        });
        versions.next()
    }

    /// 4.7.2 is a 4.7, and 4.7 is a 4.7.0.
    fn is_a(&self, other: &Self) -> bool {
        let numbers = self.0.iter().copied().chain(repeat(0));
        other.0.iter().zip(numbers).all(|(one, own)| *one == own)
    }

    fn has_same_start(&self, other: &Self) -> bool {
        self.0.iter().take(2).eq(other.0.iter().take(2))
    }
}

impl Display for ProgramVersion {
    fn fmt(&self, text: &mut Formatter) -> fmt::Result {
        let numbers: Vec<_> = self.0.iter().map(ToString::to_string).collect();
        text.write_str(&numbers.join("."))
    }
}

impl UsedVersion {
    pub fn is_as_needed(&self) -> bool {
        self.used.is_a(&self.needed)
    }
}

/// The program for the project in this folder. `programs` has at least one, and the first is used when nothing tells which
/// one is needed.
pub fn choose_program(
    name: &str,
    programs: &[PathBuf],
    settings: Option<&VersionSettings>,
    project: &Path,
) -> Result<Chosen, RunningError> {
    let first = || Chosen {
        program: programs[0].clone(),
        version: None,
    };
    let Some(settings) = settings else {
        return Ok(first());
    };
    let written = settings.written.iter();
    let mut needed = written.filter_map(|one| Some((read_written(project, one)?, one)));
    let Some((needed, WrittenVersion { answer_has, .. })) = needed.next() else {
        return Ok(first());
    };
    let answers = programs
        .iter()
        .filter_map(|program| Some((program, ask_version(name, program, &settings.ask)?)));
    let answers: Vec<_> = answers.collect();
    let is_right_kind = |(_, said): &&(_, String)| said.contains(answer_has);
    let found = answers.iter().filter(is_right_kind);
    let found =
        found.filter_map(|(program, said)| Some((*program, ProgramVersion::find_in(said)?)));
    let found: Vec<_> = found.collect();
    if found.is_empty() && !answers.is_empty() {
        return Err(RunningError::OtherKind {
            name: name.to_owned(),
            needed,
            kind: answer_has.clone(),
        });
    }
    let versions: Vec<_> = found.iter().map(|(_, version)| version).collect();
    let Some(newest) = versions.iter().max() else {
        return Ok(first());
    };
    let Some(best) = choose(&versions, &needed) else {
        return Err(RunningError::TooOld {
            name: name.to_owned(),
            needed,
            newest: (*newest).clone(),
        });
    };
    let (program, used) = &found[best];
    Ok(Chosen {
        program: (*program).clone(),
        version: Some(UsedVersion {
            name: name.to_owned(),
            needed,
            used: used.clone(),
        }),
    })
}

/// The newest that is the needed one, or else the closest newer one, because a program mostly opens older projects. A small
/// step back also works. Of the same version the first is used.
fn choose(versions: &[&ProgramVersion], needed: &ProgramVersion) -> Option<usize> {
    let newest_of = |fits: &dyn Fn(&ProgramVersion) -> bool| {
        let fitting = (0..versions.len()).filter(|&place| fits(versions[place]));
        fitting.max_by_key(|&place| (versions[place], Reverse(place)))
    };
    let closest_newer = || {
        let newer = (0..versions.len()).filter(|&place| versions[place] > needed);
        newer.min_by_key(|&place| versions[place])
    };
    newest_of(&|version| version.is_a(needed))
        .or_else(closest_newer)
        .or_else(|| newest_of(&|version| version.has_same_start(needed)))
}

/// Null when the project doesn't have the file, or the text is not in it.
fn read_written(project: &Path, written: &WrittenVersion) -> Option<ProgramVersion> {
    let names = Glob::new(&written.file).ok()?.compile_matcher();
    let entries = fs::read_dir(project).ok()?.flatten();
    let mut files: Vec<_> = entries
        .filter(|entry| names.is_match(entry.file_name()))
        .map(|entry| entry.path())
        .collect();
    files.sort();
    files.iter().find_map(|file| {
        let content = fs::read_to_string(file).ok()?;
        let mut lines = content.lines();
        lines.find_map(|line| ProgramVersion::find_in(line.split_once(&written.after)?.1))
    })
}

/// All that it says. Null when it gives no answer. After an answer, it is only asked again when the program changed.
fn ask_version(name: &str, program: &Path, ask: &[String]) -> Option<String> {
    type Known = HashMap<(PathBuf, SystemTime), String>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);

    let written_at = fs::metadata(program).and_then(|about| about.modified());
    let key = (program.to_owned(), written_at.ok()?);
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(said) = known.get(&key) {
        return Some(said.clone());
    }
    let command = make_command(program, ask, &Default::default(), &Vec::new());
    // The first start can be slow, so another time it can still answer.
    let said = run(name, command, LONGEST_ANSWER).ok()?;
    known.insert(key, said.clone());
    Some(said)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn version(text: &str) -> ProgramVersion {
        ProgramVersion::find_in(text).unwrap()
    }

    #[test]
    fn a_version_is_found_in_what_a_program_says() {
        let found = |text| ProgramVersion::find_in(text).map(|version| version.to_string());

        let godot = found("4.7.2.stable.mono.official.ed1daf0bf");
        assert_eq!(godot.as_deref(), Some("4.7.2"));
        let blender = found("Blender 5.1.1\n\tbuild date: 2026-04-14");
        assert_eq!(blender.as_deref(), Some("5.1.1"));
        assert_eq!(found("version 7, made in 2026."), None);
    }

    #[test]
    fn the_closest_version_that_can_open_the_project_is_used() {
        let best = |installed: &[&str], needed| {
            let versions: Vec<_> = installed.iter().map(|text| version(text)).collect();
            let versions: Vec<_> = versions.iter().collect();
            choose(&versions, &version(needed))
        };

        assert_eq!(best(&["4.2.2", "4.7.1", "4.7.2", "4.10.0"], "4.7"), Some(2));
        assert_eq!(best(&["4.7.2", "4.7.1"], "4.7.1"), Some(1));
        assert_eq!(best(&["4.10.0", "4.2.2", "4.7.2"], "4.6"), Some(2));
        assert_eq!(best(&["4.2.2", "4.7.1"], "4.7.2"), Some(1));
        assert_eq!(best(&["4.7.2", "4.7.2"], "4.7"), Some(0));
        assert_eq!(best(&["4.2.2", "4.6.2"], "4.7"), None);
        // The first of a row has no last number.
        assert_eq!(best(&["4.8", "4.7"], "4.7.0"), Some(1));
        assert_eq!(best(&["4.7", "4.7.2"], "4.7.1"), Some(1));
    }

    #[test]
    fn a_project_tells_which_version_it_needs() {
        let project = TempDir::new().unwrap();
        let write = |name, text| fs::write(project.path().join(name), text).unwrap();
        let read = |file: &str, after: &str| {
            let written = WrittenVersion {
                file: file.to_owned(),
                after: after.to_owned(),
                answer_has: String::new(),
            };
            let found = read_written(project.path(), &written);
            found.map(|version| version.to_string())
        };
        write(
            "project.godot",
            "config_version=5\nconfig/features=PackedStringArray(\"4.7\", \"C#\")\n",
        );
        write("Game.csproj", "<Project Sdk=\"Godot.NET.Sdk/4.7.2\">");

        assert_eq!(read("*.csproj", "Godot.NET.Sdk/").as_deref(), Some("4.7.2"));
        assert_eq!(
            read("project.godot", "config/features=").as_deref(),
            Some("4.7")
        );
        assert_eq!(read("project.godot", "other="), None);
        assert_eq!(read("none.txt", ""), None);
    }
}
