//! Finds edits with nothing to follow: comments, imports, layout, and the same small edit in many files.

use std::collections::{HashMap, HashSet};

use similar::{Algorithm, DiffTag, capture_diff_slices};
use streaming_iterator::StreamingIterator as _;
use tree_sitter::{Parser, QueryCursor};

use crate::groups::changed_file::{ChangedFile, FileKind};
use crate::language::Language;
use crate::patch::{LineKind, Patch, PatchLine};

/// In how many files the same edit has to be before it counts as repeated.
const FILES_FOR_REPEATED: usize = 4;
/// A longer edit is always worth reading.
const LONGEST_SMALL_EDIT: usize = 40;

/// Changed lines that touch each other.
pub(super) struct Edit {
    line_count: usize,
    content: EditContent,
}

enum EditContent {
    /// Only comments, imports or white space.
    Quiet,
    /// What was replaced by what. Empty for an edit that is too long to compare.
    Replaced(HashSet<Replacement>),
}

/// Words before and after, in lowercase.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Replacement {
    before: String,
    after: String,
}

/// Why a whole file needs no careful reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QuietReason {
    NoCode,
    RepeatedEdit,
}

/// Which files have only quiet edits, and how many lines of the others are quiet.
pub(super) struct QuietFiles {
    pub reasons: Vec<Option<QuietReason>>,
    pub quiet_lines: Vec<usize>,
}

pub(super) fn read_edits(patch: &Patch, language: Option<&Language>) -> Vec<Edit> {
    let old_code = code_by_line(patch, language, LineKind::Added);
    let new_code = code_by_line(patch, language, LineKind::Removed);
    patch
        .blocks()
        .map(|lines| {
            let tokens = |kind: LineKind| -> Vec<String> {
                lines
                    .iter()
                    .filter(|line| line.kind == kind)
                    .filter_map(|line| match kind {
                        LineKind::Removed => old_code.get(&line.old),
                        _ => new_code.get(&line.new),
                    })
                    .flat_map(|code| split_tokens(code))
                    .collect()
            };
            let (before, after) = (tokens(LineKind::Removed), tokens(LineKind::Added));
            Edit {
                line_count: lines.len(),
                content: compare(&before, &after, lines.len()),
            }
        })
        .collect()
}

impl QuietFiles {
    pub fn find(files: &[ChangedFile]) -> Self {
        let mut files_with: HashMap<&Replacement, usize> = HashMap::new();
        for file in files {
            let own: HashSet<&Replacement> =
                file.edits.iter().flat_map(Edit::replacements).collect();
            for replacement in own {
                *files_with.entry(replacement).or_default() += 1;
            }
        }
        let is_repeated = |replacement: &Replacement, file: &ChangedFile| {
            // Outside tests, a line that only came or went can be real work.
            let is_replacement = !replacement.before.is_empty() && !replacement.after.is_empty();
            files_with[replacement] >= FILES_FOR_REPEATED
                && replacement.has_letters()
                && (is_replacement || file.is_test())
        };

        let mut found = Self {
            reasons: Vec::new(),
            quiet_lines: Vec::new(),
        };
        for file in files {
            let (mut quiet_lines, mut has_repeated) = (0, false);
            for edit in &file.edits {
                let hard: Vec<&Replacement> = edit
                    .replacements()
                    .filter(|replacement| !replacement.is_punctuation())
                    .collect();
                let is_repeated_edit =
                    !hard.is_empty() && hard.iter().all(|one| is_repeated(one, file));
                if is_repeated_edit || matches!(edit.content, EditContent::Quiet) {
                    quiet_lines += edit.line_count;
                    has_repeated |= is_repeated_edit;
                }
            }
            let can_be_quiet = matches!(
                file.kind,
                FileKind::Code | FileKind::Test | FileKind::BesideCode
            );
            let is_quiet = can_be_quiet
                && !file.is_new_or_gone
                && file.line_count > 0
                && quiet_lines == file.line_count;
            found.reasons.push(is_quiet.then_some(if has_repeated {
                QuietReason::RepeatedEdit
            } else {
                QuietReason::NoCode
            }));
            found.quiet_lines.push(quiet_lines);
        }
        found
    }
}

impl Edit {
    fn replacements(&self) -> impl Iterator<Item = &Replacement> {
        match &self.content {
            EditContent::Quiet => None,
            EditContent::Replaced(replacements) => Some(replacements),
        }
        .into_iter()
        .flatten()
    }
}

impl Replacement {
    fn has_letters(&self) -> bool {
        let mut characters = self.before.chars().chain(self.after.chars());
        characters.any(char::is_alphabetic)
    }

    /// Punctuation that comes with adding or removing something in a list.
    fn is_punctuation(&self) -> bool {
        let mut characters = self.before.chars().chain(self.after.chars());
        characters.all(|character| " ,;()[]{}".contains(character))
    }
}

fn compare(before: &[String], after: &[String], line_count: usize) -> EditContent {
    if before == after {
        return EditContent::Quiet;
    }
    if line_count > LONGEST_SMALL_EDIT {
        return EditContent::Replaced(HashSet::new());
    }
    let replacements = capture_diff_slices(Algorithm::Myers, before, after)
        .iter()
        .filter(|step| step.tag() != DiffTag::Equal)
        .map(|step| Replacement {
            before: before[step.old_range()].join(" "),
            after: after[step.new_range()].join(" "),
        })
        .collect();
    EditContent::Replaced(replacements)
}

/// The code of one side by line number, with comments and imports taken out.
fn code_by_line(
    patch: &Patch,
    language: Option<&Language>,
    other_side: LineKind,
) -> HashMap<usize, String> {
    let lines: Vec<&PatchLine> = patch
        .lines()
        .filter(|line| line.kind != other_side)
        .collect();
    let mut source = String::new();
    let mut starts = Vec::new();
    for line in &lines {
        starts.push(source.len());
        source.push_str(line.code().trim_end_matches(['\r', '\n']));
        source.push('\n');
    }
    if let Some(language) = language {
        blank_quiet_code(&mut source, language);
    }
    lines
        .iter()
        .zip(starts)
        .map(|(line, start)| {
            let number = if other_side == LineKind::Added {
                line.old
            } else {
                line.new
            };
            let end = source[start..]
                .find('\n')
                .map_or(source.len(), |end| start + end);
            (number, source[start..end].to_owned())
        })
        .collect()
}

/// Puts spaces over comments and imports, so lines keep their place.
fn blank_quiet_code(source: &mut String, language: &Language) {
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar)
        .expect("the grammar fits this tree-sitter version");
    let tree = parser
        .parse(source.as_str(), None)
        .expect("parsing without a time limit always finishes");
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&language.quiet_query, tree.root_node(), source.as_bytes());
    let mut ranges = Vec::new();
    while let Some(found) = matches.next() {
        ranges.extend(
            found
                .captures()
                .iter()
                .map(|capture| capture.node.byte_range()),
        );
    }
    for range in ranges {
        let blank: String = source[range.clone()]
            .chars()
            .flat_map(|character| {
                let replacement = if character == '\n' { '\n' } else { ' ' };
                std::iter::repeat_n(replacement, character.len_utf8())
            })
            .collect();
        source.replace_range(range, &blank);
    }
}

/// Names are cut at capitals, so `dennisPing` and `DennisChat` both have `dennis` in them.
fn split_tokens(code: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut previous = ' ';
    for character in code.chars() {
        if character.is_whitespace() {
            previous = ' ';
            continue;
        }
        let is_new_word = !character.is_alphanumeric()
            || !previous.is_alphanumeric()
            || (character.is_uppercase() && !previous.is_uppercase())
            || character.is_numeric() != previous.is_numeric();
        let lowercase = character.to_lowercase();
        match tokens.last_mut() {
            Some(token) if !is_new_word => token.extend(lowercase),
            _ => tokens.push(lowercase.collect()),
        }
        previous = character;
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_names_at_capitals_and_keeps_white_space_in_text_apart() {
        assert_eq!(
            split_tokens("dennisPing(HTTP2, \"a b\");"),
            [
                "dennis", "ping", "(", "http", "2", ",", "\"", "a", "b", "\"", ")", ";"
            ]
        );
        assert_ne!(split_tokens("\"a b\""), split_tokens("\"ab\""));
    }
}
