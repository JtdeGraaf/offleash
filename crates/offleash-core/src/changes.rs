use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io;
use std::ops::Range;
use std::path::Path;
use std::time::SystemTime;

use sha1::Sha1;
use sha2::{Digest as _, Sha256};

use crate::comments::Side;
use crate::disk::{read_about, read_from_disk};
use crate::git::{GitError, read_git_names, run_git, run_git_with_input};
use crate::patch::{LineKind, Patch, PatchLine, PatchWithoutSpaces, leave_out_spaces, read_path};
use crate::settings::Settings;
use crate::version::Version;

const WRITING: &str = "writing to a string never fails";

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

/// A change in which lines with only other spaces count as unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeWithoutSpaces {
    pub change: FileChange,
    /// For each old line that is no longer shown as removed, the new line that has its code.
    pub new_lines: HashMap<usize, usize>,
}

/// Where a piece of changed code starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeStart {
    pub side: Side,
    pub line: usize,
    /// For removed code, the new line that took its place.
    pub new_line: usize,
}

impl FileChange {
    /// Null when no line changed only in spaces. Only for showing: a review is about the whole change.
    pub fn without_spaces(&self) -> Option<ChangeWithoutSpaces> {
        let PatchWithoutSpaces { patch, new_lines } = leave_out_spaces(&self.patch)?;
        let change = Self {
            patch,
            ..self.clone()
        };
        Some(ChangeWithoutSpaces { change, new_lines })
    }

    /// One for all changed lines that touch each other.
    pub fn change_starts(&self) -> Vec<ChangeStart> {
        Patch::read(&self.patch).blocks().map(start_of).collect()
    }

    /// Where a reader who steps through it stops: at every change, and in a long piece of new code also at what is
    /// declared there. `declared` has the first line of each type and method, in order.
    pub fn places_to_stop(&self, declared: &[usize], lines_between: usize) -> Vec<ChangeStart> {
        let mut stops = Vec::new();
        for block in Patch::read(&self.patch).blocks() {
            stops.push(start_of(block));
            let mut last = block[0].new;
            for line in block.iter().filter(|line| line.kind == LineKind::Added) {
                if line.new >= last + lines_between && declared.binary_search(&line.new).is_ok() {
                    stops.push(start_of(&[*line]));
                    last = line.new;
                }
            }
        }
        stops
    }

    /// Null when nothing of the new code is in the patch.
    pub fn last_new_line(&self) -> Option<usize> {
        let patch = Patch::read(&self.patch);
        let new = patch.lines().filter(|line| line.kind != LineKind::Removed);
        new.map(|line| line.new).max()
    }

    /// The path before the change.
    pub fn old_path(&self) -> String {
        Patch::read(&self.patch)
            .renamed_from()
            .unwrap_or_else(|| self.path.clone())
    }

    /// Where an unchanged line is in the new code. Null for a removed line, or one the patch leaves out.
    pub fn new_line_of(&self, old_line: usize) -> Option<usize> {
        let patch = Patch::read(&self.patch);
        let mut lines = patch.lines();
        let line = lines.find(|line| line.kind == LineKind::Same && line.old == old_line)?;
        Some(line.new)
    }

    /// Where the code of an old line is now, or what came in its place.
    pub fn closest_new_line_of(&self, old_line: usize) -> Option<usize> {
        let patch = Patch::read(&self.patch);
        let last = patch
            .lines()
            .filter(|line| line.kind != LineKind::Removed)
            .last()?;
        let mut lines = patch.lines();
        let line = lines.find(|line| line.kind != LineKind::Added && line.old == old_line)?;
        Some(line.new.min(last.new))
    }

    /// By their numbers in the new code. Lines that touch each other are together.
    pub fn added_lines(&self) -> Vec<Range<usize>> {
        let mut added: Vec<Range<usize>> = Vec::new();
        let patch = Patch::read(&self.patch);
        for line in patch.lines().filter(|line| line.kind == LineKind::Added) {
            match added.last_mut() {
                Some(last) if last.end == line.new => last.end += 1,
                _ => added.push(line.new..line.new + 1),
            }
        }
        added
    }

    /// Each new or changed line, with its number in the new code.
    pub fn added_code(&self) -> impl Iterator<Item = (usize, &str)> {
        let patch = Patch::read(&self.patch);
        let added = patch.lines().filter(|line| line.kind == LineKind::Added);
        let added = added.map(|line| (line.new, line.code().trim_end_matches(['\r', '\n'])));
        added.collect::<Vec<_>>().into_iter()
    }

    /// Added and removed lines, with their sign in front.
    pub fn changed_lines(&self) -> Vec<&str> {
        Patch::read(&self.patch)
            .changed_lines()
            .map(|line| line.text.trim_end())
            .collect()
    }

    /// Git wrote both versions in it, and somebody still has to choose.
    pub fn has_conflict(&self) -> bool {
        let lines = self.changed_lines();
        let starts = |mark: &str| lines.iter().any(|line| line.starts_with(mark));
        starts("+<<<<<<< ") && starts("+>>>>>>> ")
    }

    /// The first changed lines that say something: no comments or empty lines, unless there is nothing else.
    pub fn telling_lines(&self, most: usize, comment_starts: &[String]) -> Vec<&str> {
        let lines = self.changed_lines();
        let is_telling = |line: &&str| {
            let code = line.get(1..).unwrap_or_default().trim_start();
            !code.is_empty() && !comment_starts.iter().any(|start| code.starts_with(start))
        };
        let telling: Vec<&str> = lines.iter().copied().filter(is_telling).collect();
        let mut shown = if telling.is_empty() { lines } else { telling };
        shown.truncate(most);
        shown
    }

    /// The same as long as the change itself is the same, also when code around it moves.
    pub fn fingerprint(&self) -> String {
        let patch = Patch::read(&self.patch);
        let mut changed_lines = patch.changed_lines().peekable();
        let mut hash = Sha256::new();
        if changed_lines.peek().is_none() {
            // Such as a binary file, which git describes without its content.
            hash.update(&self.patch);
        }
        for line in changed_lines {
            hash.update(line.text.trim_end_matches(['\r', '\n']));
            hash.update("\n");
        }
        as_hex(&hash.finalize())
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

/// Everything that changed since this version left `base`. In a worktree that is committed, edited and new files.
pub fn read_changes(
    root: &Path,
    version: &Version,
    base: &str,
    settings: &Settings,
) -> Result<Vec<FileChange>, GitError> {
    let start = match version.find_start(root, base)? {
        Some(start) => start,
        // Everything in it is new, as if it started from nothing.
        None => find_empty_tree(root)?,
    };
    let is_on_disk = *version == Version::Worktree;
    // Before the diff: a file that an agent adds to git in between is in both lists then, and not in neither.
    let new_files = if is_on_disk {
        read_git_names(root, &["ls-files", "--others", "--exclude-standard", "-z"])?
    } else {
        Vec::new()
    };
    let around = format!("--unified={}", settings.hidden_lines_around_change);
    let mut arguments = vec![
        // Paths are written as they are, also with accents in them.
        "-c",
        "core.quotePath=false",
        // The user's own git settings must not change how the patch is written.
        "-c",
        "diff.suppressBlankEmpty=false",
        "diff",
        "--submodule=short",
        // The ids of the content are all there is to tell one binary file from another.
        "--full-index",
        "--no-color",
        &around,
        "--no-ext-diff",
        "--no-textconv",
        // Not copies, which the user's settings can ask for.
        "--find-renames",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        &start,
    ];
    if let Version::Branch { commit, .. } = version {
        arguments.push(commit);
    }
    arguments.push("--");
    let patch = run_git(root, &arguments)?;
    // One file in an old encoding should not hide all other changes.
    let patch = String::from_utf8_lossy(&patch);
    let mut files: Vec<FileChange> = split_by_file(&patch)
        .map(|patch| {
            let path = path_in(patch).ok_or_else(|| {
                let heading = patch.lines().next().unwrap_or_default();
                GitError::NotUnderstood(heading.to_owned())
            })?;
            Ok(FileChange {
                changed_at: is_on_disk.then(|| read_edit_time(root, &path)).flatten(),
                is_generated: settings.generated_files.is_match(&path),
                patch: patch.to_owned(),
                path,
            })
        })
        .collect::<Result<_, GitError>>()?;
    join_replaced_files(&mut files);

    let mut listed: HashSet<String> = files.iter().map(|file| file.path.clone()).collect();
    let new_files = new_files
        .into_iter()
        // Another repository inside this one, which is no file.
        .filter(|path| !path.ends_with('/'))
        // After `git rm --cached` a file is in both lists.
        .filter(|path| listed.insert(path.clone()));
    files.extend(new_files.filter_map(|path| {
        let has_odd_name = path.contains(char::REPLACEMENT_CHARACTER);
        let content = match read_new_file(root, &path, settings.largest_new_file) {
            Ok(content) => content,
            // It is gone again by now.
            Err(error) if error.kind() == io::ErrorKind::NotFound && !has_odd_name => return None,
            // Such as a file that another program keeps to itself. It still has to be in the list.
            Err(_) => NewFile::NotReadable,
        };
        Some(FileChange {
            patch: as_new_file_patch(&path, &content),
            changed_at: read_edit_time(root, &path),
            is_generated: settings.generated_files.is_match(&path),
            path,
        })
    }));
    Ok(files)
}

/// Git writes a file that became a link, or the other way around, as one that is deleted and a new one after it.
fn join_replaced_files(files: &mut Vec<FileChange>) {
    files.dedup_by(|added, deleted| {
        let is_same = added.path == deleted.path;
        if is_same {
            deleted.patch = join_replaced(&added.path, &deleted.patch, &added.patch);
        }
        is_same
    });
}

fn join_replaced(path: &str, deleted: &str, added: &str) -> String {
    // Both have one hunk with the whole file. A binary file has none.
    let lines_in = |patch: &'_ str| -> String {
        let after_header = patch.lines().skip_while(|line| !line.starts_with("@@"));
        let lines = after_header.skip(1).map(|line| format!("{line}\n"));
        lines.collect()
    };
    let (deleted_lines, added_lines) = (lines_in(deleted), lines_in(added));
    let count = |lines: &str, sign| lines.lines().filter(|line| line.starts_with(sign)).count();
    let mode = |patch: &str, start| {
        let line = patch.lines().find_map(|line| line.strip_prefix(start));
        line.unwrap_or_default().to_owned()
    };
    format!(
        "diff --git a/{path} b/{path}\nold mode {}\nnew mode {}\n--- a/{path}\n+++ b/{path}\n\
         @@ -1,{} +1,{} @@\n{deleted_lines}{added_lines}",
        mode(deleted, "deleted file mode "),
        mode(added, "new file mode "),
        count(&deleted_lines, '-'),
        count(&added_lines, '+'),
    )
}

fn find_empty_tree(root: &Path) -> Result<String, GitError> {
    let id = run_git_with_input(
        root,
        &["hash-object", "-t", "tree", "--stdin"],
        String::new(),
    )?;
    Ok(String::from_utf8_lossy(&id).trim_end().to_owned())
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
    read_about(root, path).ok()?.modified().ok()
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
    let after = |start: &str, folder: &str| {
        let written = headers().find_map(|line| line.strip_prefix(start))?;
        // Git ends a path with a tab when there is a space in it.
        let path = read_path(written.trim_end_matches('\t'));
        path.strip_prefix(folder).map(str::to_owned)
    };
    let named = after("+++ ", "b/")
        .or_else(|| after("--- ", "a/"))
        .or_else(|| after("rename to ", ""));
    if named.is_some() {
        return named;
    }
    // Without changed text only the first line has the path, twice: `a/logo.png b/logo.png`.
    let both = patch.lines().next()?.strip_prefix("diff --git ")?;
    let (_, second) = both.split_at_checked(both.len() / 2 + 1)?;
    read_path(second).strip_prefix("b/").map(str::to_owned)
}

/// What there is to show of a file that git doesn't know yet.
enum NewFile {
    Content(Vec<u8>),
    /// Reading it after every edit takes too long. The text is different after it changed.
    TooLarge(String),
    NotReadable,
}

fn read_new_file(root: &Path, path: &str, largest: u64) -> io::Result<NewFile> {
    let about = read_about(root, path)?;
    if !about.is_file() || about.len() <= largest {
        return read_from_disk(root, path).map(NewFile::Content);
    }
    let written_at = about.modified()?.duration_since(SystemTime::UNIX_EPOCH);
    let written_at = written_at.unwrap_or_default().as_nanos();
    Ok(NewFile::TooLarge(format!(
        "{:x}{written_at:x}",
        about.len()
    )))
}

fn as_new_file_patch(path: &str, file: &NewFile) -> String {
    let mut patch = format!("diff --git a/{path} b/{path}\nnew file mode 100644\n");
    let id = match file {
        NewFile::Content(content) => Some(git_id(content)),
        NewFile::TooLarge(id) => Some(id.clone()),
        NewFile::NotReadable => None,
    };
    if let Some(id) = id {
        // As git writes it. Without text it is the only sign that the content changed.
        let nothing = "0".repeat(40);
        writeln!(patch, "index {nothing}..{id}").expect(WRITING);
    }
    let content = match file {
        NewFile::Content(content) if content.is_empty() => return patch,
        NewFile::Content(content) if !content.contains(&0) => content,
        _ => {
            patch.push_str(&format!("Binary files /dev/null and b/{path} differ\n"));
            return patch;
        }
    };

    let source = String::from_utf8_lossy(content);
    let count = source.split_inclusive('\n').count();
    write!(
        patch,
        "--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n"
    )
    .expect(WRITING);
    for line in source.split_inclusive('\n') {
        patch.push('+');
        patch.push_str(line);
    }
    if !source.ends_with('\n') {
        patch.push_str("\n\\ No newline at end of file\n");
    }
    patch
}

/// The id git gives a file with this content.
fn git_id(content: &[u8]) -> String {
    let mut hash = Sha1::new();
    hash.update(format!("blob {}\0", content.len()));
    hash.update(content);
    as_hex(&hash.finalize())
}

fn as_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The first added or removed line, in the new code, from where two patches of one file differ.
fn first_difference(old: &str, new: &str) -> Option<usize> {
    let (old, new) = (Patch::read(old), Patch::read(new));
    let new_lines: Vec<&PatchLine> = new.lines().collect();
    let same = old
        .lines()
        .zip(&new_lines)
        .take_while(|(old_line, new_line)| old_line.text == new_line.text)
        .count();
    let is_changed = |line: &&&PatchLine| line.kind != LineKind::Same;
    new_lines[same..]
        .iter()
        .find(is_changed)
        // When a change was undone, the last one left is the closest.
        .or_else(|| new_lines.iter().rfind(is_changed))
        .map(|line| line.new)
}

fn start_of(block: &[PatchLine]) -> ChangeStart {
    let first = block[0];
    let (side, line) = match first.kind {
        LineKind::Removed => (Side::Old, first.old),
        LineKind::Added | LineKind::Same => (Side::New, first.new),
    };
    ChangeStart {
        side,
        line,
        new_line: first.new,
    }
}
