//! Finds a program that is on this PC, also when it is not on `PATH`.

use std::path::{Path, PathBuf};
use std::{env, fs};

use globset::Glob;

use crate::platform::{file_names, is_program};
use crate::program::find_program;

/// How far a folder is searched. An unpacked program is mostly in a folder of its own.
const DEEPEST: usize = 3;

/// The first one that is there. The settings tell how each can be written.
pub fn find_first(programs: &[String]) -> Option<PathBuf> {
    let mut found = programs
        .iter()
        .flat_map(|one| find_fitting_one(one, programs));
    found.next()
}

/// All that are there, in the same order.
pub fn find_all(programs: &[String]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for program in programs
        .iter()
        .flat_map(|one| find_fitting_one(one, programs))
    {
        if !found.contains(&program) {
            found.push(program);
        }
    }
    found
}

/// `all` has the names to look for in a folder.
fn find_fitting_one(program: &str, all: &[String]) -> Vec<PathBuf> {
    if is_name(program) {
        return find_program(program).into_iter().collect();
    }
    let Some(pattern) = fill_in_folders(program) else {
        return Vec::new();
    };
    let names: Vec<_> = all.iter().filter(|one| is_name(one)).collect();
    let names: Vec<_> = names.iter().map(|name| name.to_lowercase()).collect();
    let fitting = find_fitting(&pattern).into_iter();
    let found = fitting.flat_map(|path| match Path::new(&path) {
        folder if folder.is_absolute() && folder.is_dir() => {
            find_in_folder(folder, &names, DEEPEST)
        }
        _ => find_program(&path).into_iter().collect(),
    });
    found.collect()
}

fn is_name(program: &str) -> bool {
    !program.contains(['/', '\\'])
}

/// Inside of the named folder, a folder with the program is searched no further, because the rest are parts of it.
fn find_in_folder(folder: &Path, names: &[String], deepest: usize) -> Vec<PathBuf> {
    let mut inside = list_names(&folder.to_string_lossy());
    inside.sort_by(|one, other| other.cmp(one));
    let has_name = |inside: &&String| names.iter().any(|name| is_version_of(name, inside));
    let programs = inside.iter().filter(has_name).map(|name| folder.join(name));
    let mut programs: Vec<_> = programs.filter(|path| is_program(path)).collect();
    let is_unpacked_program = !programs.is_empty() && deepest < DEEPEST;
    if is_unpacked_program || deepest == 0 {
        return programs;
    }
    let folders = inside.iter().map(|name| folder.join(name));
    // Code that an agent works on can have programs in it, and those are not the ones of the user.
    let folders = folders.filter(|path| path.is_dir() && !path.join(".git").exists());
    programs.extend(folders.flat_map(|folder| find_in_folder(&folder, names, deepest - 1)));
    programs
}

/// Such as `Godot_v4.7-stable` for `godot`, and not `godot-tools`.
fn is_version_of(name: &str, file: &str) -> bool {
    let file = file.to_lowercase();
    let is_name_itself = file_names(name).contains(&file);
    let after = file.strip_prefix(name).map(|after| {
        let after = after.trim_start_matches(['_', '-', ' ', '.']);
        after.strip_prefix('v').unwrap_or(after)
    });
    is_name_itself
        || after.is_some_and(|after| after.starts_with(|first: char| first.is_ascii_digit()))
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
pub fn find_fitting(pattern: &str) -> Vec<String> {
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
    fn every_version_in_a_folder_is_found() {
        let folder = TempDir::new().unwrap();
        let ending = std::env::consts::EXE_SUFFIX;
        let git = find_program("git").unwrap();
        let copies = [
            "one/Paint_1",
            "two/inside/paint_2",
            "two/inside/parts/paint_part",
            "other",
            "paint_0",
            "paint-tools",
            "worktree/paint_3",
        ];
        let copies = copies.map(|name| folder.path().join(format!("{name}{ending}")));
        for copy in &copies {
            fs::create_dir_all(copy.parent().unwrap()).unwrap();
            fs::copy(&git, copy).unwrap();
        }
        fs::write(folder.path().join("paint_4.txt"), "").unwrap();
        // How git marks a worktree.
        fs::write(folder.path().join("worktree/.git"), "").unwrap();
        let programs = [
            "paint".to_owned(),
            folder.path().to_str().unwrap().to_owned(),
        ];

        assert_eq!(
            find_all(&programs),
            [&copies[4], &copies[1], &copies[0]].map(Clone::clone)
        );
        assert_eq!(find_first(&programs).as_ref(), Some(&copies[4]));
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
