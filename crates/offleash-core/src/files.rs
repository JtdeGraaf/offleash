//! The files of a repository, as a tree to look through.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use crate::git::{GitError, read_git};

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

/// Every file git knows or would add, so ignored folders stay out.
pub fn list_files(root: &Path) -> Result<Vec<String>, GitError> {
    let listing = read_git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    let files: BTreeSet<&str> = listing
        .split_terminator('\0')
        // Another repository inside this one is no file.
        .filter(|path| !path.ends_with('/'))
        .collect();
    Ok(files.into_iter().map(str::to_owned).collect())
}

/// The rows to show with these folders open. Folders come before files, as in an IDE.
pub fn show_tree(files: &[String], open_folders: &HashSet<String>) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    let paths: Vec<&str> = files.iter().map(String::as_str).collect();
    add_folder(&paths, "", 0, open_folders, &mut rows);
    rows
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
