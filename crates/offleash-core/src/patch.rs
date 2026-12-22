//! Takes git patches apart line by line.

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

    fn has_header(&self, start: &str) -> bool {
        self.header.lines().any(|line| line.starts_with(start))
    }

    pub fn changed_lines(&self) -> impl Iterator<Item = &PatchLine<'a>> {
        self.lines().filter(|line| line.kind != LineKind::Same)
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
    fn knows_new_and_deleted_files() {
        let new_file = Patch::read("diff --git a/a b/a\nnew file mode 100644\n");
        let deleted_file = Patch::read("diff --git a/a b/a\ndeleted file mode 100644\n");

        assert!(new_file.is_new_file() && !new_file.is_deleted_file());
        assert!(deleted_file.is_deleted_file() && !deleted_file.is_new_file());
    }
}
