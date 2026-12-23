//! Takes git patches apart line by line.

use std::fmt::Write as _;

use similar::{Algorithm, ChangeTag, TextDiff};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineKind {
    Same,
    Added,
    Removed,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PatchLine<'a> {
    pub kind: LineKind,
    /// As in the patch, with its sign in front and its line ending.
    pub text: &'a str,
    /// The line in the old code. For an added line, the one that follows it.
    pub old: usize,
    /// The line in the new code. For a removed line, the one that took its place.
    pub new: usize,
}

pub(crate) struct Patch<'a> {
    /// Everything above the first hunk, such as the paths.
    header: &'a str,
    /// Git's word for one connected piece of a changed file. Each starts with `@@` and its line numbers.
    hunks: Vec<Vec<PatchLine<'a>>>,
}

/// Git writes a path with a quote, a backslash or a character that can't be shown between quotes, as C does.
pub(crate) fn read_path(written: &str) -> String {
    let quoted = written.strip_prefix('"');
    let Some(quoted) = quoted.and_then(|path| path.strip_suffix('"')) else {
        return written.to_owned();
    };
    let mut path = String::new();
    let mut characters = quoted.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            path.push(character);
            continue;
        }
        path.extend(characters.next().map(|escaped| match escaped {
            'a' => '\x07',
            'b' => '\x08',
            't' => '\t',
            'n' => '\n',
            'v' => '\x0b',
            'f' => '\x0c',
            'r' => '\r',
            // Any other one is its number in three octal digits.
            '0'..='7' => {
                let digits = [Some(escaped), characters.next(), characters.next()];
                let digits = digits.into_iter().flatten();
                let number = digits.filter_map(|digit| digit.to_digit(8));
                char::from(number.fold(0, |sum, digit| sum * 8 + digit) as u8)
            }
            quote_or_backslash => quote_or_backslash,
        }));
    }
    path
}

impl<'a> PatchLine<'a> {
    /// Without the sign in front.
    pub fn code(&self) -> &'a str {
        self.text.get(1..).unwrap_or_default()
    }
}

impl<'a> Patch<'a> {
    pub fn read(patch: &'a str) -> Self {
        let mut header_end = patch.len();
        let mut position = 0;
        let mut hunks: Vec<Vec<PatchLine>> = Vec::new();
        let (mut old, mut new) = (0, 0);
        for text in patch.split_inclusive('\n') {
            let start = position;
            position += text.len();
            if text.starts_with("@@") {
                header_end = header_end.min(start);
                old = start_after(text, '-').unwrap_or_default().max(1);
                new = start_after(text, '+').unwrap_or_default().max(1);
                hunks.push(Vec::new());
                continue;
            }
            let Some(hunk) = hunks.last_mut() else {
                continue;
            };
            let kind = match text.chars().next() {
                Some(' ') => LineKind::Same,
                Some('+') => LineKind::Added,
                Some('-') => LineKind::Removed,
                // Such as the note that the file has no new line at the end.
                _ => continue,
            };
            hunk.push(PatchLine {
                kind,
                text,
                old,
                new,
            });
            old += usize::from(kind != LineKind::Added);
            new += usize::from(kind != LineKind::Removed);
        }
        Self {
            header: &patch[..header_end],
            hunks,
        }
    }

    pub fn lines(&self) -> impl Iterator<Item = &PatchLine<'a>> {
        self.hunks.iter().flatten()
    }

    /// Changed lines that touch each other.
    pub fn blocks(&self) -> impl Iterator<Item = &[PatchLine<'a>]> {
        self.hunks
            .iter()
            .flat_map(|hunk| hunk.split(|line| line.kind == LineKind::Same))
            .filter(|block| !block.is_empty())
    }

    pub fn is_new_file(&self) -> bool {
        self.has_header("new file mode")
    }

    pub fn is_deleted_file(&self) -> bool {
        self.has_header("deleted file mode")
    }

    /// Null when the file kept its name.
    pub fn renamed_from(&self) -> Option<String> {
        let mut lines = self.header.lines();
        let path = lines.find_map(|line| line.strip_prefix("rename from "))?;
        Some(read_path(path))
    }

    fn has_header(&self, start: &str) -> bool {
        self.header.lines().any(|line| line.starts_with(start))
    }

    pub fn changed_lines(&self) -> impl Iterator<Item = &PatchLine<'a>> {
        self.lines().filter(|line| line.kind != LineKind::Same)
    }
}

/// A patch from the new code of one patch to the new code of another. Null when a patch leaves out part of the file,
/// or when the new code is the same.
pub(crate) fn patch_between(
    path: &str,
    before: &str,
    now: &str,
    lines_around_change: usize,
) -> Option<String> {
    let before = whole_new_code(&Patch::read(before), lines_around_change)?;
    let now = whole_new_code(&Patch::read(now), lines_around_change)?;
    if before == now {
        return None;
    }
    let mut patch = format!(
        "--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,{} @@\n",
        before.len(),
        now.len()
    );
    let lines = TextDiff::configure()
        .algorithm(Algorithm::Patience)
        .diff_slices(&before, &now);
    for line in lines.iter_all_changes() {
        let sign = match line.tag() {
            ChangeTag::Equal => ' ',
            ChangeTag::Delete => '-',
            ChangeTag::Insert => '+',
        };
        writeln!(patch, "{sign}{}", line.value()).expect("writing to a string never fails");
    }
    Some(patch)
}

/// Null when the patch doesn't have every line, such as for a huge or deleted file.
fn whole_new_code<'a>(patch: &Patch<'a>, lines_around_change: usize) -> Option<Vec<&'a str>> {
    let [hunk] = patch.hunks.as_slice() else {
        return None;
    };
    let lines: Vec<&PatchLine> = hunk
        .iter()
        .filter(|line| line.kind != LineKind::Removed)
        .collect();
    let starts_at_top = lines.first()?.new == 1;
    let unchanged_at_end = hunk
        .iter()
        .rev()
        .take_while(|line| line.kind == LineKind::Same)
        .count();
    if !starts_at_top || unchanged_at_end >= lines_around_change {
        return None;
    }
    let code = |line: &&PatchLine<'a>| line.code().trim_end_matches(['\r', '\n']);
    Some(lines.iter().map(code).collect())
}

/// `@@ -3,2 +5,4 @@` starts at line 3 of the old code, after the minus, and line 5 of the new.
fn start_after(hunk: &str, sign: char) -> Option<usize> {
    let (_, after_sign) = hunk.split_once(sign)?;
    after_sign.split([',', ' ']).next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_the_lines_of_both_sides_and_keeps_touching_changes_together() {
        let patch = Patch::read(
            "--- a/a.txt\n+++ b/a.txt\n@@ -1,4 +1,5 @@\n one\n-two\n+2\n three\n+extra\n four\n",
        );

        let lines: Vec<_> = patch
            .changed_lines()
            .map(|line| (line.text.trim_end(), line.old, line.new))
            .collect();
        let blocks: Vec<usize> = patch.blocks().map(<[_]>::len).collect();

        assert_eq!(lines, [("-two", 2, 2), ("+2", 3, 2), ("+extra", 4, 4)]);
        assert_eq!(blocks, [2, 1]);
    }

    #[test]
    fn the_patch_between_two_patches_has_only_what_is_new() {
        let reviewed = "+++ b/a\n@@ -1,3 +1,4 @@\n one\n-two\n+2\n+extra\n three\n";
        let now = "+++ b/a\n@@ -1,3 +1,4 @@\n one\n-two\n+2\n+changed\n three\n";

        let between = |before, now, around| patch_between("a", before, now, around);

        assert_eq!(
            between(reviewed, now, 9).unwrap(),
            "--- a/a\n+++ b/a\n@@ -1,4 +1,4 @@\n one\n 2\n-extra\n+changed\n three\n"
        );
        assert_eq!(between(reviewed, reviewed, 9), None);
        // One unchanged line at the end can mean that more was left out.
        assert_eq!(between(reviewed, now, 1), None);
        let starts_later = now.replace("@@ -1,3 +1,4 @@", "@@ -5,3 +5,4 @@");
        assert_eq!(between(reviewed, &starts_later, 9), None);
        assert_eq!(
            between(
                reviewed,
                "deleted file mode 100644\n@@ -1 +0,0 @@\n-one\n",
                9
            ),
            None
        );
    }

    #[test]
    fn knows_new_and_deleted_files() {
        let new_file = Patch::read("diff --git a/a b/a\nnew file mode 100644\n");
        let deleted_file = Patch::read("diff --git a/a b/a\ndeleted file mode 100644\n");

        assert!(new_file.is_new_file() && !new_file.is_deleted_file());
        assert!(deleted_file.is_deleted_file() && !deleted_file.is_new_file());
    }
}
