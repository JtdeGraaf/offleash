//! The lines an agent changed for an answer, so the user can go there.

use std::path::{Component, Path};
use std::{fs, io};

use thiserror::Error;

use crate::comments::{CommentPlace, Side};
use crate::platform::with_slashes;

/// Why an answer can't lead there. Nothing is saved then.
#[derive(Debug, Error)]
pub enum PlaceMistake {
    #[error("{0} is not a file in this worktree. Give its path relative to the worktree")]
    NotInWorktree(String),
    #[error("{0} could not be read: {1}")]
    NotReadable(String, #[source] io::Error),
    #[error("{path} has {lines} lines, so there is no line {line}")]
    NoSuchLine {
        path: String,
        line: usize,
        lines: usize,
    },
}

/// A line of a file as it is on disk now, with its code to find it back after edits.
pub fn find_place(root: &Path, file: &str, line: usize) -> Result<CommentPlace, PlaceMistake> {
    let path = with_slashes(file);
    let mut parts = Path::new(&path).components();
    let is_inside = parts.all(|part| matches!(part, Component::Normal(_)));
    let on_disk = root.join(&path);
    if !is_inside || !on_disk.is_file() {
        return Err(PlaceMistake::NotInWorktree(path));
    }
    let content = match fs::read(on_disk) {
        Ok(content) => content,
        Err(error) => return Err(PlaceMistake::NotReadable(path, error)),
    };
    let text = String::from_utf8_lossy(&content);
    let code = line
        .checked_sub(1)
        .and_then(|index| text.lines().nth(index));
    match code {
        Some(code) => Ok(CommentPlace {
            path,
            side: Side::New,
            line,
            lines_above: 0,
            code: code.to_owned(),
        }),
        None => Err(PlaceMistake::NoSuchLine {
            lines: text.lines().count(),
            path,
            line,
        }),
    }
}
