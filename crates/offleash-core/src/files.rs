//! The files of a repository, as a tree to look through.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::git::{GitError, read_git_names};

/// One visible line of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    /// The whole path, with slashes.
    pub path: String,
    /// What to show: the last part of the path, or the whole path in search results.
    pub name: String,
    pub depth: usize,
    /// Null for a file.
    pub is_open: Option<bool>,
}

/// One line of files that are listed in their folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderRow {
    Folder {
        /// The whole path, with slashes.
        path: String,
        /// What to show. Folders with nothing but one folder in them are on one line, such as `src/shop/orders`.
        name: String,
        depth: usize,
        is_open: bool,
    },
    /// By its place in the list.
    File { file: usize, depth: usize },
}

/// Every file git knows or would add, so ignored folders stay out.
pub fn list_files(root: &Path) -> Result<Vec<String>, GitError> {
    let listing = read_git_names(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    let files: BTreeSet<String> = listing
        .into_iter()
        // Another repository inside this one is no file.
        .filter(|path| !path.ends_with('/'))
        .collect();
    Ok(files.into_iter().collect())
}

/// The rows to show with these folders open. Folders come before files, as in an IDE.
pub fn show_tree(files: &[String], open_folders: &HashSet<String>) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    let paths: Vec<&str> = files.iter().map(String::as_str).collect();
    add_folder(&paths, "", 0, open_folders, &mut rows);
    rows
}

/// The files in the order of the list, as far as their folders allow: the order can be the one to read them in.
pub fn put_in_folders(files: &[&str], closed_folders: &HashSet<String>) -> Vec<FolderRow> {
    let mut rows = Vec::new();
    let all = (0..files.len()).collect();
    add_listed(files, all, "", 0, closed_folders, &mut rows);
    rows
}

/// `listed` are the files in `folder`, which ends with a slash.
fn add_listed(
    files: &[&str],
    listed: Vec<usize>,
    folder: &str,
    depth: usize,
    closed_folders: &HashSet<String>,
    rows: &mut Vec<FolderRow>,
) {
    let name_of = |file: usize| files[file][folder.len()..].split_once('/');
    let mut in_folders: HashMap<&str, Vec<usize>> = HashMap::new();
    for &file in &listed {
        if let Some((name, _)) = name_of(file) {
            in_folders.entry(name).or_default().push(file);
        }
    }
    for file in listed {
        let Some((name, _)) = name_of(file) else {
            rows.push(FolderRow::File { file, depth });
            continue;
        };
        // Null when an earlier file already added it.
        let Some(inside) = in_folders.remove(name) else {
            continue;
        };
        let mut inner_folder = format!("{folder}{name}/");
        while let Some(deeper) = only_folder_in(files, &inside, &inner_folder) {
            inner_folder = deeper;
        }
        let path = inner_folder.trim_end_matches('/').to_owned();
        let is_open = !closed_folders.contains(&path);
        rows.push(FolderRow::Folder {
            name: path[folder.len()..].to_owned(),
            path,
            depth,
            is_open,
        });
        if is_open {
            let depth = depth + 1;
            add_listed(files, inside, &inner_folder, depth, closed_folders, rows);
        }
    }
}

/// Null when there is something else in the folder too.
fn only_folder_in(files: &[&str], inside: &[usize], folder: &str) -> Option<String> {
    let first = files[*inside.first()?];
    let (name, _) = first[folder.len()..].split_once('/')?;
    let deeper = format!("{folder}{name}/");
    let is_only_one = inside.iter().all(|&file| files[file].starts_with(&deeper));
    is_only_one.then_some(deeper)
}

/// The files with all searched words in their path. A match in the file name comes first.
pub fn search_files(files: &[String], search: &str) -> Vec<TreeRow> {
    let search = search.to_lowercase();
    let words: Vec<&str> = search.split_whitespace().collect();
    let mut found: Vec<(bool, &String)> = files
        .iter()
        .filter_map(|path| {
            let lowercase_path = path.to_lowercase();
            let is_match = words.iter().all(|word| lowercase_path.contains(word));
            let is_in_name = words
                .iter()
                .all(|word| last_part(&lowercase_path).contains(word));
            is_match.then_some((!is_in_name, path))
        })
        .collect();
    found.sort();
    found
        .into_iter()
        .map(|(_, path)| TreeRow {
            path: path.clone(),
            name: path.clone(),
            depth: 0,
            is_open: None,
        })
        .collect()
}

fn add_folder(
    paths: &[&str],
    folder: &str,
    depth: usize,
    open_folders: &HashSet<String>,
    rows: &mut Vec<TreeRow>,
) {
    let mut files = Vec::new();
    let mut rest = paths;
    while let Some(first) = rest.first() {
        let Some((name, _)) = first[folder.len()..].split_once('/') else {
            files.push(TreeRow {
                path: (*first).to_owned(),
                name: first[folder.len()..].to_owned(),
                depth,
                is_open: None,
            });
            rest = &rest[1..];
            continue;
        };
        // The paths are sorted, so everything in one folder is together.
        let inner_folder = format!("{folder}{name}/");
        let count = rest
            .iter()
            .take_while(|path| path.starts_with(&inner_folder))
            .count();
        let path = inner_folder.trim_end_matches('/').to_owned();
        let is_open = open_folders.contains(&path);
        rows.push(TreeRow {
            path,
            name: name.to_owned(),
            depth,
            is_open: Some(is_open),
        });
        if is_open {
            add_folder(&rest[..count], &inner_folder, depth + 1, open_folders, rows);
        }
        rest = &rest[count..];
    }
    rows.append(&mut files);
}

fn last_part(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
