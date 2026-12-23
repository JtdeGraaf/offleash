//! Finds edits with nothing to follow: comments, imports, layout, and the same small edit in many files.

use std::collections::{HashMap, HashSet};

use similar::{Algorithm, DiffTag, capture_diff_slices};
use streaming_iterator::StreamingIterator as _;
use tree_sitter::{Parser, QueryCursor};

use crate::groups::changed_file::{ChangedFile, FileKind};
use crate::index::Index;
use crate::language::Language;
use crate::patch::{LineKind, Patch, PatchLine};
use crate::settings::RepeatedEdits;

/// Changed lines that touch each other.
pub(super) struct Edit {
    line_count: usize,
    content: EditContent,
    /// Old and new names, when only names were replaced. Null when anything else changed too.
    renames: Option<Vec<(String, String)>>,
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

pub(super) fn read_edits(
    patch: &Patch,
    language: Option<&Language>,
    settings: &RepeatedEdits,
) -> Vec<Edit> {
    let quotes = settings.quotes.as_slice();
    let old_code = code_by_line(patch, language, LineKind::Added);
    let new_code = code_by_line(patch, language, LineKind::Removed);
    patch
        .blocks()
        .map(|lines| {
            let code = |kind: LineKind| -> String {
                let code: Vec<&str> = lines
                    .iter()
                    .filter(|line| line.kind == kind)
                    .filter_map(|line| match kind {
                        LineKind::Removed => old_code.get(&line.old),
                        _ => new_code.get(&line.new),
                    })
                    .map(String::as_str)
                    .collect();
                code.join("\n")
            };
            let (before, after) = (code(LineKind::Removed), code(LineKind::Added));
            // Without a known language, white space can mean something, as in Python.
            let is_same = match language {
                Some(_) => without_layout(&before, quotes) == without_layout(&after, quotes),
                None => before == after,
            };
            Edit {
                line_count: lines.len(),
                content: if is_same {
                    EditContent::Quiet
                } else if lines.len() > settings.longest {
                    EditContent::Replaced(HashSet::new())
                } else {
                    find_replacements(&split_tokens(&before), &split_tokens(&after))
                },
                renames: find_renames(&before, &after, quotes),
            }
        })
        .collect()
}

impl QuietFiles {
    pub fn find(files: &[ChangedFile], index: &Index, settings: &RepeatedEdits) -> Self {
        let mut files_with: HashMap<&Replacement, usize> = HashMap::new();
        for file in files {
            let own: HashSet<&Replacement> =
                file.edits.iter().flat_map(Edit::replacements).collect();
            for replacement in own {
                *files_with.entry(replacement).or_default() += 1;
            }
        }
        let is_repeated = |replacement: &Replacement| {
            files_with[replacement] >= settings.fewest_files && replacement.has_letters()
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
                let is_repeated_edit = !hard.is_empty()
                    && hard.iter().all(|one| is_repeated(one))
                    // Outside tests, the same edit in many files can still change what the program does.
                    && (file.is_test() || edit.only_renames(index));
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
    /// The new name exists and the old one is gone, so this is not another type or value.
    fn only_renames(&self, index: &Index) -> bool {
        self.renames.as_ref().is_some_and(|renames| {
            renames
                .iter()
                .all(|(old, new)| index.declares(new) && !index.declares(old))
        })
    }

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

fn find_replacements(before: &[String], after: &[String]) -> EditContent {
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

/// Null when more than names changed, or when text in quotes may have changed.
fn find_renames(before: &str, after: &str, quotes: &[char]) -> Option<Vec<(String, String)>> {
    if before.contains(quotes) || after.contains(quotes) {
        return None;
    }
    let (before, after) = (split_names(before), split_names(after));
    let mut renames = Vec::new();
    for step in capture_diff_slices(Algorithm::Myers, &before, &after) {
        if step.tag() == DiffTag::Equal {
            continue;
        }
        let (old, new) = (&before[step.old_range()], &after[step.new_range()]);
        if old.len() != new.len() || !old.iter().chain(new).all(|part| is_name(part)) {
            return None;
        }
        renames.extend(
            old.iter()
                .zip(new)
                .map(|(old, new)| (old.to_string(), new.to_string())),
        );
    }
    Some(renames)
}

/// Whole names, and every other character by itself.
fn split_names(code: &str) -> Vec<&str> {
    let is_in_name = |character: char| character.is_alphanumeric() || character == '_';
    code.split_inclusive(|character| !is_in_name(character))
        .flat_map(|part| {
            let end = part
                .trim_end_matches(|character| !is_in_name(character))
                .len();
            [&part[..end], &part[end..]]
        })
        .filter(|part| !part.trim().is_empty())
        .collect()
}

fn is_name(part: &str) -> bool {
    part.starts_with(|character: char| character.is_alphabetic() || character == '_')
}

/// Keeps white space in quotes, and one space where words would otherwise become one.
fn without_layout(code: &str, quotes: &[char]) -> String {
    let mut result = String::new();
    let mut quote = None;
    let mut has_gap = false;
    for character in code.chars() {
        if quote.is_none() && character.is_whitespace() {
            has_gap = true;
            continue;
        }
        let is_word = |character: char| character.is_alphanumeric() || character == '_';
        if has_gap && is_word(character) && result.ends_with(is_word) {
            result.push(' ');
        }
        has_gap = false;
        result.push(character);
        if quote == Some(character) {
            quote = None;
        } else if quote.is_none() && quotes.contains(&character) {
            quote = Some(character);
        }
    }
    result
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

    const QUOTES: [char; 2] = ['"', '\''];

    #[test]
    fn layout_is_only_white_space_outside_quotes() {
        assert_eq!(
            without_layout("fn  a( ) {\n}", &QUOTES),
            without_layout("fn a() {}", &QUOTES)
        );
        assert_ne!(
            without_layout("\"a  b\"", &QUOTES),
            without_layout("\"a b\"", &QUOTES)
        );
        assert_ne!(
            without_layout("let a", &QUOTES),
            without_layout("leta", &QUOTES)
        );
        assert_ne!(
            without_layout("Admin", &QUOTES),
            without_layout("admin", &QUOTES)
        );
    }

    #[test]
    fn a_rename_replaces_names_and_nothing_else() {
        let names = |old: &str, new: &str| Some(vec![(old.to_owned(), new.to_owned())]);
        assert_eq!(
            find_renames("Old a;", "New a;", &QUOTES),
            names("Old", "New")
        );
        assert_eq!(
            find_renames("old.go(1)", "new.go(1)", &QUOTES),
            names("old", "new")
        );
        assert_eq!(find_renames("go(1)", "go(2)", &QUOTES), None);
        assert_eq!(find_renames("a", "!a", &QUOTES), None);
        assert_eq!(find_renames("go(\"Old\")", "go(\"New\")", &QUOTES), None);
    }

    #[test]
    fn cuts_names_at_capitals() {
        assert_eq!(
            split_tokens("dennisPing(HTTP2, \"a b\");"),
            [
                "dennis", "ping", "(", "http", "2", ",", "\"", "a", "b", "\"", ")", ";"
            ]
        );
    }
}
