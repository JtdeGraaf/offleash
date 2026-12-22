//! Takes git patches apart line by line, and makes smaller ones out of them.

use std::fmt::Write as _;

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
    /// Git says below it that the file ends here without a new line.
    has_no_line_end: bool,
}

pub(crate) struct Patch<'a> {
    /// Everything above the first hunk, such as the paths.
    header: &'a str,
    /// Git's word for one connected piece of a changed file. Each starts with `@@` and its line numbers.
    hunks: Vec<Vec<PatchLine<'a>>>,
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
                _ => {
                    if let Some(line) = hunk.last_mut() {
                        line.has_no_line_end = true;
                    }
                    continue;
                }
            };
            hunk.push(PatchLine {
                kind,
                text,
                old,
                new,
                has_no_line_end: false,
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

    pub fn changed_lines(&self) -> impl Iterator<Item = &PatchLine<'a>> {
        self.lines().filter(|line| line.kind != LineKind::Same)
    }

    /// The same patch with only some of its changed lines. Null when none are left.
    pub fn with_only(&self, is_kept: impl Fn(&PatchLine) -> bool) -> Option<String> {
        let mut patch = self.header.to_owned();
        for hunk in &self.hunks {
            // Another change in between can't be left out quietly: the line numbers would be wrong.
            let pieces = hunk.split(|line| line.kind != LineKind::Same && !is_kept(line));
            for piece in pieces.filter(|piece| has_change(piece)) {
                write_hunk(piece, &mut patch);
            }
        }
        (patch.len() > self.header.len()).then_some(patch)
    }
}

fn has_change(lines: &[PatchLine]) -> bool {
    lines.iter().any(|line| line.kind != LineKind::Same)
}

fn write_hunk(lines: &[PatchLine], patch: &mut String) {
    let count = |other: LineKind| lines.iter().filter(|line| line.kind != other).count();
    let (old_count, new_count) = (count(LineKind::Added), count(LineKind::Removed));
    // Git names the line above when one side has no lines.
    let start = |line: usize, count: usize| if count == 0 { line - 1 } else { line };
    writeln!(
        patch,
        "@@ -{},{old_count} +{},{new_count} @@",
        start(lines[0].old, old_count),
        start(lines[0].new, new_count)
    )
    .expect("writing to a string never fails");
    for line in lines {
        patch.push_str(line.text);
        if line.has_no_line_end {
            patch.push_str("\\ No newline at end of file\n");
        }
    }
}

/// `@@ -3,2 +5,4 @@` starts at line 3 of the old code, after the minus, and line 5 of the new.
fn start_after(hunk: &str, sign: char) -> Option<usize> {
    let (_, after_sign) = hunk.split_once(sign)?;
    after_sign.split([',', ' ']).next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "--- a/a.txt\n+++ b/a.txt\n";

    #[test]
    fn keeps_some_changes_with_the_right_line_numbers() {
        let patch = format!(
            "{HEADER}@@ -1,6 +1,7 @@\n one\n-two\n+2\n three\n+extra\n four\n five\n-six\n+6\n"
        );
        let patch = Patch::read(&patch);

        assert_eq!(
            patch.with_only(|line| line.new >= 5).unwrap(),
            format!("{HEADER}@@ -4,3 +5,3 @@\n four\n five\n-six\n+6\n")
        );
        assert_eq!(
            patch.with_only(|line| line.new == 4).unwrap(),
            format!("{HEADER}@@ -3,3 +3,4 @@\n three\n+extra\n four\n five\n")
        );
        assert!(patch.with_only(|_| false).is_none());
    }

    #[test]
    fn a_piece_of_a_new_file_has_no_old_lines() {
        let patch =
            format!("{HEADER}@@ -0,0 +1,3 @@\n+one\n+two\n+three\n\\ No newline at end of file\n");

        assert_eq!(
            Patch::read(&patch).with_only(|line| line.new > 1).unwrap(),
            format!("{HEADER}@@ -0,0 +2,2 @@\n+two\n+three\n\\ No newline at end of file\n")
        );
    }
}
