use std::cmp::Reverse;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

use globset::GlobSet;
use sha2::{Digest as _, Sha256};

use crate::git::{GitError, read_git, run_git};

/// One changed file, with its change as a git patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub patch: String,
    /// Null when it isn't known, such as for a file that was deleted before the app looked.
    pub changed_at: Option<SystemTime>,
    /// Nobody wrote it by hand.
    pub is_generated: bool,
}

impl FileChange {
    /// Where an unchanged line is in the new code. Null for a removed line, or one the patch leaves out.
    pub fn new_line_of(&self, old_line: usize) -> Option<usize> {
        let (mut next_old, mut next_new) = (None, None);
        for text in self.patch.lines() {
            if text.starts_with("@@") {
                next_old = start_after(text, '-');
                next_new = start_after(text, '+');
                continue;
            }
            let (Some(old), Some(new)) = (&mut next_old, &mut next_new) else {
                continue;
            };
            match text.chars().next() {
                Some(' ') if *old == old_line => return Some(*new),
                Some(' ') => {
                    *old += 1;
                    *new += 1;
                }
                Some('-') => *old += 1,
                Some('+') => *new += 1,
                _ => {}
            }
        }
        None
    }

    /// The same as long as the change itself is the same, also when code around it moves.
    pub fn fingerprint(&self) -> String {
        let mut changed_lines = self
            .patch
            .lines()
            .skip_while(|line| !line.starts_with("@@"))
            .filter(|line| line.starts_with(['+', '-']))
            .peekable();
        let mut hash = Sha256::new();
        if changed_lines.peek().is_none() {
            // Such as a binary file, which git describes without its content.
            hash.update(&self.patch);
        }
        for line in changed_lines {
            hash.update(line);
            hash.update("\n");
        }
        hash.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// A file that changed since the last look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    /// The first line that is different now. Null when nothing of the file is left to show.
    pub line: Option<usize>,
}

/// Everything a worktree changed, with the latest change on top and generated files last.
#[derive(Debug, Default)]
pub struct Changes(Vec<FileChange>);

impl Changes {
    pub fn new(mut files: Vec<FileChange>) -> Self {
        sort_latest_first(&mut files);
        Self(files)
    }

    pub fn files(&self) -> &[FileChange] {
        &self.0
    }

    /// Takes over what the worktree looks like now and tells what is different, latest first.
    pub fn update(&mut self, mut files: Vec<FileChange>, now: SystemTime) -> Vec<Edit> {
        let mut before: HashMap<String, FileChange> = self
            .0
            .drain(..)
            .map(|file| (file.path.clone(), file))
            .collect();
        let mut lines: HashMap<String, Option<usize>> = HashMap::new();
        for file in &mut files {
            match before.remove(&file.path) {
                Some(old) if old.patch == file.patch => file.changed_at = old.changed_at,
                old => {
                    file.changed_at = Some(file.changed_at.unwrap_or(now));
                    let old_patch = old.map(|old| old.patch).unwrap_or_default();
                    lines.insert(file.path.clone(), first_difference(&old_patch, &file.patch));
                }
            }
        }
        sort_latest_first(&mut files);

        let mut edits: Vec<Edit> = files
            .iter()
            .filter_map(|file| {
                let line = lines.remove(&file.path)?;
                Some(Edit {
                    path: file.path.clone(),
                    line,
                })
            })
            .collect();
        // What is left went back to how the base has it.
        edits.extend(before.into_keys().map(|path| Edit { path, line: None }));
        self.0 = files;
        edits
    }
}

/// Everything in the worktree that changed since it left `base`: committed, edited and new files.
pub fn read_changes(
    root: &Path,
    base: &str,
    generated_files: &GlobSet,
) -> Result<Vec<FileChange>, GitError> {
    let patch = run_git(
        root,
        &[
            // Paths are written as they are, also with accents in them.
            "-c",
            "core.quotePath=false",
            "diff",
            // The user's own git settings must not change how the patch is written.
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--merge-base",
            "--end-of-options",
            base,
            "--",
        ],
    )?;
    // One file in an old encoding should not hide all other changes.
    let patch = String::from_utf8_lossy(&patch);
    let mut files: Vec<FileChange> = split_by_file(&patch)
        .filter_map(|patch| {
            let path = path_in(patch)?;
            Some(FileChange {
                changed_at: read_edit_time(root, &path),
                is_generated: generated_files.is_match(&path),
                patch: patch.to_owned(),
                path,
            })
        })
        .collect();

    let new_files = read_git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    // A file can be gone again by now, and another repository inside this one is no file.
    files.extend(new_files.split_terminator('\0').filter_map(|path| {
        let content = fs::read(root.join(path)).ok()?;
        Some(FileChange {
            path: path.to_owned(),
            patch: as_new_file_patch(path, &content),
            changed_at: read_edit_time(root, path),
            is_generated: generated_files.is_match(path),
        })
    }));
    Ok(files)
}

fn sort_latest_first(files: &mut [FileChange]) {
    files.sort_by(|one, other| {
        let order = |file: &FileChange| (file.is_generated, Reverse(file.changed_at));
        order(one)
            .cmp(&order(other))
            .then_with(|| one.path.cmp(&other.path))
    });
}

fn read_edit_time(root: &Path, path: &str) -> Option<SystemTime> {
    fs::metadata(root.join(path)).ok()?.modified().ok()
}

/// Code in a patch always starts with a space, plus, minus or backslash, so this never cuts in it.
fn split_by_file(patch: &str) -> impl Iterator<Item = &str> {
    let starts: Vec<usize> = patch
        .match_indices("diff --git ")
        .map(|(position, _)| position)
        .filter(|&position| position == 0 || patch[..position].ends_with('\n'))
        .collect();
    let ends: Vec<usize> = starts
        .iter()
        .skip(1)
        .copied()
        .chain([patch.len()])
        .collect();
    starts
        .into_iter()
        .zip(ends)
        .map(|(start, end)| &patch[start..end])
}

fn path_in(patch: &str) -> Option<String> {
    let headers = || patch.lines().take_while(|line| !line.starts_with("@@"));
    let after = |start: &str| headers().find_map(|line| line.strip_prefix(start));
    let named = after("+++ b/")
        .or_else(|| after("--- a/"))
        .or_else(|| after("rename to "))
        // Git ends a path with a tab when there is a space in it.
        .map(|path| path.trim_end_matches('\t'));
    if let Some(path) = named {
        return Some(path.to_owned());
    }
    // Without changed text only the first line has the path, twice: `a/logo.png b/logo.png`.
    let both = patch.lines().next()?.strip_prefix("diff --git ")?;
    let (_, second) = both.split_at_checked(both.len() / 2 + 1)?;
    second.strip_prefix("b/").map(str::to_owned)
}

fn as_new_file_patch(path: &str, content: &[u8]) -> String {
    let mut patch = format!("diff --git a/{path} b/{path}\nnew file mode 100644\n");
    if content.is_empty() {
        return patch;
    }
    if content.contains(&0) {
        patch.push_str(&format!("Binary files /dev/null and b/{path} differ\n"));
        return patch;
    }

    let source = String::from_utf8_lossy(content);
    let count = source.split_inclusive('\n').count();
    write!(
        patch,
        "--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n"
    )
    .expect("writing to a string never fails");
    for line in source.split_inclusive('\n') {
        patch.push('+');
        patch.push_str(line);
    }
    if !source.ends_with('\n') {
        patch.push_str("\n\\ No newline at end of file\n");
    }
    patch
}

/// The first added or removed line, in the new code, from where two patches of one file differ.
fn first_difference(old: &str, new: &str) -> Option<usize> {
    let new_lines = lines_with_numbers(new);
    let same = lines_with_numbers(old)
        .iter()
        .zip(&new_lines)
        .take_while(|((_, old_text), (_, new_text))| old_text == new_text)
        .count();
    let is_changed = |(_, text): &&(usize, &str)| !text.starts_with(' ');
    new_lines[same..]
        .iter()
        .find(is_changed)
        // When a change was undone, the last one left is the closest.
        .or_else(|| new_lines.iter().rfind(is_changed))
        .map(|(line, _)| *line)
}

/// The code lines of a patch with their line number in the new code.
fn lines_with_numbers(patch: &str) -> Vec<(usize, &str)> {
    let mut next_line = None;
    let mut lines = Vec::new();
    for text in patch.lines() {
        if text.starts_with("@@") {
            next_line = start_after(text, '+');
        } else if let Some(line) = next_line {
            if text.starts_with(['+', ' ']) {
                lines.push((line, text));
                next_line = Some(line + 1);
            } else if text.starts_with('-') {
                lines.push((line.max(1), text));
            }
        }
    }
    lines
}

/// `@@ -3,2 +5,4 @@` starts at line 3 of the old code, after the minus, and line 5 of the new.
fn start_after(hunk: &str, sign: char) -> Option<usize> {
    let (_, after_sign) = hunk.split_once(sign)?;
    after_sign.split([',', ' ']).next()?.parse().ok()
}
