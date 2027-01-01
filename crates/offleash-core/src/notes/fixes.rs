//! The code that a comment was about, and what an agent made of it.

use std::path::Path;

use rusqlite::{OptionalExtension as _, params};

use crate::changes::FileChange;
use crate::commented::CommentedStore;
use crate::comments::{Comment, CommentPlace, Side};
use crate::database::DatabaseError;
use crate::notes::NoteStore;
use crate::patch::{LineKind, Patch, PatchLine};
use crate::version::Version;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentedCode {
    pub path: String,
    /// Empty for a comment on a whole file.
    pub lines: Vec<String>,
}

/// Null for a comment that is not about a file. An agent can have changed the code by now, so its fix is looked at too.
pub fn find_commented_code(
    notes: &NoteStore,
    root: &Path,
    version: &Version,
    comment: &Comment,
) -> Result<Option<CommentedCode>, DatabaseError> {
    let Some(path) = comment.about.path() else {
        return Ok(None);
    };
    let mut lines = Vec::new();
    if let Some(place) = comment.about.lines() {
        if place.lines_above > 0 && place.side == Side::New {
            let content = version.read_file(root, path).unwrap_or_default();
            lines.extend(lines_above(&String::from_utf8_lossy(&content), place));
        }
        lines.push(place.code.clone());
        let fix = notes.read_fix(comment.id)?.unwrap_or_default();
        let removed = fix.lines().filter_map(|line| line.strip_prefix('-'));
        lines.extend(removed.map(str::to_owned));
    }
    Ok(Some(CommentedCode {
        path: path.to_owned(),
        lines,
    }))
}

/// Nothing when the last line is no longer in the file.
fn lines_above(content: &str, place: &CommentPlace) -> Vec<String> {
    let all: Vec<&str> = content.lines().collect();
    let same = (0..all.len()).filter(|at| all[*at].trim_end() == place.code.trim_end());
    let Some(last) = same.min_by_key(|at| (at + 1).abs_diff(place.line)) else {
        return Vec::new();
    };
    let above = &all[last.saturating_sub(place.lines_above)..last];
    above.iter().map(|line| (*line).to_owned()).collect()
}

/// Keeps what changed near the line of a comment since the user sent it. Nothing when that can't be told, such as when the
/// agent changed something else for it.
pub fn remember_fix(
    notes: &mut NoteStore,
    commented: &CommentedStore,
    comment: &Comment,
    changes: &[FileChange],
    lines_around: usize,
) -> Result<(), DatabaseError> {
    let Some(place) = comment.about.lines() else {
        return Ok(());
    };
    let change = changes.iter().find(|change| change.path == place.path);
    let (Some(change), Some(before)) = (change, commented.read()?) else {
        return Ok(());
    };
    // Without the earlier code, everything in the file would seem to be the fix.
    if place.side == Side::Old || !before.has(&place.path) {
        return Ok(());
    }
    // Of a very long file the end can be missing. That is not near the change.
    let Some(since) = before.since(change, usize::MAX) else {
        return Ok(());
    };
    match find_fix(&since.patch, place, lines_around) {
        Some(fix) => notes.save_fix(comment.id, &fix),
        None => Ok(()),
    }
}

/// The change at the commented lines, or else the closest one, with a few lines around it. Nothing when nothing changed that
/// close.
fn find_fix(patch: &str, place: &CommentPlace, lines_around: usize) -> Option<String> {
    let patch = Patch::read(patch);
    let lines: Vec<&PatchLine> = patch.lines().collect();
    let is_commented = |line: &&PatchLine| {
        line.kind != LineKind::Added && line.code().trim_end() == place.code.trim_end()
    };
    let old = lines.iter().copied().filter(is_commented);
    let last = old.min_by_key(|line| line.old.abs_diff(place.line))?.old;
    let first = last.saturating_sub(place.lines_above);
    let distance = |line: &PatchLine| {
        let below = line.old.saturating_sub(last);
        below.max(first.saturating_sub(line.old))
    };

    let is_same = |line: &PatchLine| line.kind == LineKind::Same;
    let mut blocks = Vec::new();
    let mut start = 0;
    for block in lines.chunk_by(|one, next| is_same(one) == is_same(next)) {
        let end = start + block.len();
        if !is_same(block[0]) {
            let closest = block.iter().map(|line| distance(line)).min()?;
            blocks.push((closest, start..end));
        }
        start = end;
    }
    let (closest, block) = blocks.into_iter().min_by_key(|(closest, _)| *closest)?;
    if closest > lines_around {
        return None;
    }
    let start = block.start.saturating_sub(lines_around);
    let end = (block.end + lines_around).min(lines.len());
    let shown = lines[start..end].iter().map(|line| line.text.trim_end());
    Some(shown.collect::<Vec<_>>().join("\n"))
}

impl NoteStore {
    fn save_fix(&mut self, comment: i64, change: &str) -> Result<(), DatabaseError> {
        self.change(|connection| {
            connection.execute(
                "INSERT OR REPLACE INTO comment_fixes (comment, change) VALUES (?1, ?2)",
                params![comment, change],
            )?;
            Ok(())
        })
    }

    fn read_fix(&self, comment: i64) -> Result<Option<String>, DatabaseError> {
        let fix = self.0.query_row(
            "SELECT change FROM comment_fixes WHERE comment = ?1",
            [comment],
            |row| row.get(0),
        );
        Ok(fix.optional()?)
    }
}
