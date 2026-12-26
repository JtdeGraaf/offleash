//! Takes git patches apart line by line.

use std::collections::HashMap;
use std::fmt::Write as _;

use similar::{Algorithm, ChangeTag, DiffTag, TextDiff, capture_diff_slices};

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

    /// Without lines to show.
    pub fn is_binary(&self) -> bool {
        self.has_header("Binary files ")
    }

    /// The names git has for the old and the new content. Null for the side where there is no file, and for both when only
    /// something else changed, such as the path.
    pub fn content_ids(&self) -> Option<(Option<&'a str>, Option<&'a str>)> {
        let mut lines = self.header.lines();
        let ids = lines.find_map(|line| line.strip_prefix("index "))?;
        let (before, now) = ids.split(' ').next()?.split_once("..")?;
        let known = |id: &'a str| id.contains(|digit| digit != '0').then_some(id);
        Some((known(before), known(now)))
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

/// What is between two versions of a change.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Between {
    /// The new code is the same.
    Same,
    /// A patch leaves out part of the file.
    NotKnown,
    Patch(String),
}

/// From the new code of one patch to the new code of another.
pub(crate) fn patch_between(
    path: &str,
    before: &str,
    now: &str,
    lines_around_change: usize,
) -> Between {
    let (before, now) = (Patch::read(before), Patch::read(now));
    let whole = |patch| whole_new_code(patch, lines_around_change);
    let (Some(before), Some(now)) = (whole(&before), whole(&now)) else {
        return Between::NotKnown;
    };
    if before == now {
        return Between::Same;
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
    Between::Patch(patch)
}

/// A patch that shows lines with only other spaces as unchanged.
pub(crate) struct PatchWithoutSpaces {
    pub patch: String,
    /// For each old line that is no longer shown as removed, the new line that has its code.
    pub new_lines: HashMap<usize, usize>,
}

/// Null when no line changed only in spaces. The line numbers stay as they were.
pub(crate) fn leave_out_spaces(patch: &str) -> Option<PatchWithoutSpaces> {
    let read = Patch::read(patch);
    let headings = patch
        .split_inclusive('\n')
        .filter(|line| line.starts_with("@@"));
    let mut written = read.header.to_owned();
    let mut new_lines = HashMap::new();
    for (hunk, heading) in read.hunks.iter().zip(headings) {
        written.push_str(heading);
        let is_same = |line: &PatchLine| line.kind == LineKind::Same;
        for lines in hunk.chunk_by(|one, next| is_same(one) == is_same(next)) {
            if is_same(&lines[0]) {
                lines
                    .iter()
                    .for_each(|line| push_line(&mut written, line.text));
            } else {
                write_without_spaces(lines, &mut written, &mut new_lines);
            }
        }
    }
    (!new_lines.is_empty()).then_some(PatchWithoutSpaces {
        patch: written,
        new_lines,
    })
}

/// A removed and an added line with the same words become one unchanged line.
fn write_without_spaces(
    block: &[PatchLine],
    written: &mut String,
    new_lines: &mut HashMap<usize, usize>,
) {
    let of_kind =
        |kind| -> Vec<&PatchLine> { block.iter().filter(|line| line.kind == kind).collect() };
    let (removed, added) = (of_kind(LineKind::Removed), of_kind(LineKind::Added));
    let words = |lines: &[&PatchLine]| -> Vec<Vec<String>> {
        let words = |line: &&PatchLine| line.code().split_whitespace().map(str::to_owned).collect();
        lines.iter().map(words).collect()
    };
    for step in capture_diff_slices(Algorithm::Patience, &words(&removed), &words(&added)) {
        let (old, new) = (&removed[step.old_range()], &added[step.new_range()]);
        if step.tag() == DiffTag::Equal {
            for (old, new) in old.iter().zip(new) {
                push_line(written, &format!(" {}", new.code()));
                new_lines.insert(old.old, new.new);
            }
        } else {
            for line in old.iter().chain(new) {
                push_line(written, line.text);
            }
        }
    }
}

/// The last line of a file can be without a line ending, but not in the middle of a patch.
fn push_line(patch: &mut String, line: &str) {
    patch.push_str(line);
    if !line.ends_with('\n') {
        patch.push('\n');
    }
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
            between(reviewed, now, 9),
            Between::Patch(
                "--- a/a\n+++ b/a\n@@ -1,4 +1,4 @@\n one\n 2\n-extra\n+changed\n three\n"
                    .to_owned()
            )
        );
        assert_eq!(between(reviewed, reviewed, 9), Between::Same);
        // One unchanged line at the end can mean that more was left out.
        assert_eq!(between(reviewed, now, 1), Between::NotKnown);
        let starts_later = now.replace("@@ -1,3 +1,4 @@", "@@ -5,3 +5,4 @@");
        assert_eq!(between(reviewed, &starts_later, 9), Between::NotKnown);
        assert_eq!(
            between(
                reviewed,
                "deleted file mode 100644\n@@ -1 +0,0 @@\n-one\n",
                9
            ),
            Between::NotKnown
        );
    }

    #[test]
    fn a_line_with_only_other_spaces_becomes_an_unchanged_one() {
        let patch = "+++ b/a\n@@ -1,5 +1,6 @@\n top\n-one\n-two\n-three  3\n+if new {\n+  one\n+  2\n\
                     +  three 3\n end\n";

        let without = leave_out_spaces(patch).unwrap();

        assert_eq!(
            without.patch,
            "+++ b/a\n@@ -1,5 +1,6 @@\n top\n+if new {\n   one\n-two\n+  2\n   three 3\n end\n"
        );
        assert_eq!(without.new_lines, HashMap::from([(2, 3), (4, 5)]));
    }

    #[test]
    fn code_that_really_changed_is_never_left_out() {
        for patch in [
            "+++ b/a\n@@ -1 +1 @@\n-one two\n+onetwo\n",
            "+++ b/a\n@@ -1 +1,2 @@\n one\n+\n",
            "+++ b/a\n@@ -1,3 +1,3 @@\n-one\n two\n+  one\n",
        ] {
            assert!(leave_out_spaces(patch).is_none(), "{patch}");
        }
    }

    #[test]
    fn the_note_about_the_end_of_the_file_is_no_line() {
        let patch = "+++ b/a\n@@ -1 +1 @@\n-one\n\\ No newline at end of file\n+one\n";

        assert_eq!(
            leave_out_spaces(patch).unwrap().patch,
            "+++ b/a\n@@ -1 +1 @@\n one\n"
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
