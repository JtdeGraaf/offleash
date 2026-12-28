//! Finds a program that is on this PC, also when it is not on `PATH`.

use std::path::PathBuf;
use std::{env, fs};

use globset::Glob;

use crate::program::find_program;

/// The first one that is there. The settings tell how each can be written.
pub fn find_first(programs: &[String]) -> Option<PathBuf> {
    programs.iter().find_map(|program| find_one(program))
}

/// All that are there, in the same order.
pub fn find_all(programs: &[String]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for program in programs.iter().filter_map(|program| find_one(program)) {
        if !found.contains(&program) {
            found.push(program);
        }
    }
    found
}

fn find_one(program: &str) -> Option<PathBuf> {
    if !program.contains(['/', '\\']) {
        return find_program(program);
    }
    let fitting = find_fitting(&fill_in_folders(program)?);
    fitting.into_iter().find_map(|path| find_program(&path))
}

/// Null when this PC has no such folder, as on another system.
fn fill_in_folders(path: &str) -> Option<String> {
    let Some((before, rest)) = path.split_once("${") else {
        return Some(path.to_owned());
    };
    let (name, after) = rest.split_once('}')?;
    let folder = env::var(name).ok()?;
    fill_in_folders(&format!("{before}{folder}{after}"))
}

/// The last names first, because those are mostly the newest versions.
fn find_fitting(pattern: &str) -> Vec<String> {
    let pattern = pattern.replace('\\', "/");
    let mut found = vec![String::new()];
    for (number, part) in pattern.split('/').enumerate() {
        let start = |folder: String| match number {
            0 => folder,
            _ => folder + "/",
        };
        let folders = found.into_iter().map(start);
        found = match Glob::new(part) {
            Ok(names) if part.contains('*') => {
                let names = names.compile_matcher();
                let inside = folders.flat_map(|folder| {
                    let mut inside = list_names(&folder);
                    inside.retain(|name| names.is_match(name));
                    inside.sort_by(|one, other| other.cmp(one));
                    inside
                        .into_iter()
                        .map(move |name| format!("{folder}{name}"))
                });
                inside.collect()
            }
            _ => folders.map(|folder| folder + part).collect(),
        };
    }
    found
}

fn list_names(folder: &str) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
    names.collect()
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn the_last_version_of_a_program_comes_first() {
        let folder = TempDir::new().unwrap();
        let root = folder.path().to_str().unwrap().replace('\\', "/");
        for name in ["Paint 1", "Paint 2", "Other 3"] {
            fs::create_dir(folder.path().join(name)).unwrap();
        }

        assert_eq!(
            find_fitting(&format!("{root}/Paint */paint.exe")),
            [
                format!("{root}/Paint 2/paint.exe"),
                format!("{root}/Paint 1/paint.exe")
            ]
        );
        assert_eq!(find_fitting(&format!("{root}/None */paint.exe")), [""; 0]);
    }

    #[test]
    fn a_folder_of_another_system_is_skipped() {
        let programs = ["${NOT_ON_THIS_PC}/git", "not-on-this-pc", "git"];

        assert!(
            find_first(
                &programs[..2]
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            )
            .is_none()
        );
        assert!(find_first(&programs.map(str::to_owned)).is_some());
    }
}
