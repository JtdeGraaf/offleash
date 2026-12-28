//! The files and the code that a text of an AI tool names, so the reader can go there.

use std::collections::BTreeSet;
use std::ops::Range;

use crate::index::Index;

/// A text without the backticks around names, and where its names lead to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkedText {
    pub text: String,
    pub links: Vec<NamedPlace>,
    /// Names between backticks that are not in the changes.
    pub unknown: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedPlace {
    /// Where the name is in the text, in bytes.
    pub range: Range<usize>,
    pub path: String,
    /// Null for a whole file.
    pub line: Option<usize>,
}

/// `closest` are the files the text is about. A name that is also somewhere else in `changed` means the one in there.
pub fn link_names(
    text: &str,
    index: &Index,
    closest: &[String],
    changed: &BTreeSet<String>,
) -> LinkedText {
    let find = |name: &str, is_marked: bool| {
        find_file(name, closest, changed).or_else(|| {
            let looks_like_code = is_marked || looks_like_code(name);
            let in_closest = || find_declared(name, index, closest.iter());
            let in_changed = || find_declared(name, index, changed.iter());
            looks_like_code.then(|| in_closest().or_else(in_changed))?
        })
    };
    let mut linked = LinkedText::default();
    // Without a second backtick, the first is only a character.
    let has_pairs = text.matches('`').count().is_multiple_of(2);
    let parts = text.split(|character| has_pairs && character == '`');
    for (number, part) in parts.enumerate() {
        let is_marked = number % 2 == 1;
        for word in split_names(part) {
            let start = linked.text.len();
            linked.text.push_str(word);
            let name = word.trim_end_matches(['.', ':']);
            if name.is_empty() {
                continue;
            }
            match find(name, is_marked) {
                Some((path, line)) => linked.links.push(NamedPlace {
                    range: start..start + name.len(),
                    path,
                    line,
                }),
                None if is_marked && word == part && is_name(name) => {
                    linked.unknown.push(name.to_owned());
                }
                None => {}
            }
        }
    }
    linked
}

/// All of the text, cut before and after everything that can be a name.
fn split_names(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let is_in_name = rest.chars().next().map(can_be_in_name)?;
        let end = rest.find(|character| can_be_in_name(character) != is_in_name);
        let mut end = end.unwrap_or(rest.len());
        if is_in_name && rest[end..].starts_with("()") {
            end += 2;
        }
        let (word, after) = rest.split_at(end);
        rest = after;
        Some(word)
    })
}

fn can_be_in_name(character: char) -> bool {
    character.is_alphanumeric() || "_./\\:-".contains(character)
}

fn is_name(text: &str) -> bool {
    text.trim_end_matches("()").chars().all(can_be_in_name)
}

/// A word such as `read` is more often just a word.
fn looks_like_code(name: &str) -> bool {
    let has_inner_capital = name.chars().skip(1).any(char::is_uppercase);
    let has_small_letter = name.chars().any(char::is_lowercase);
    name.ends_with("()") || name.contains('_') || (has_inner_capital && has_small_letter)
}

/// A changed file by the end of its path, with a line when there is one behind it, such as `cart/Cart.java:12`.
/// Of more files with that name, the first of the closest ones is meant.
fn find_file(
    name: &str,
    closest: &[String],
    changed: &BTreeSet<String>,
) -> Option<(String, Option<usize>)> {
    let name = name.replace('\\', "/");
    let numbered = name.split_once(':');
    let numbered = numbered.and_then(|(path, line)| Some((path, line.parse().ok()?)));
    let (path, line) = match numbered {
        Some((path, line)) => (path, Some(line)),
        None => (name.as_str(), None),
    };
    if !path.contains('.') {
        return None;
    }
    if changed.contains(path) {
        return Some((path.to_owned(), line));
    }
    let end = format!("/{path}");
    let in_closest = closest.iter().find(|one| one.ends_with(&end));
    let found =
        in_closest.or_else(|| only_one(changed.iter().filter(|one| one.ends_with(&end))))?;
    Some((found.clone(), line))
}

/// Null when there are more of that name, because any of them can be meant.
fn find_declared<'a>(
    name: &str,
    index: &Index,
    files: impl Iterator<Item = &'a String>,
) -> Option<(String, Option<usize>)> {
    let name = name.trim_end_matches("()");
    // Such as `Cart::total` or `cart.total`.
    let name = name.rsplit([':', '.']).next().unwrap_or(name);
    let declared = files.flat_map(|path| {
        let symbols = index.files().get(path).into_iter();
        symbols.flat_map(move |symbols| {
            let types = symbols.types.iter().filter(|one| !one.is_addition);
            let types = types.map(|one| (one.name.as_str(), one.line));
            let methods = symbols.methods.iter();
            let methods = methods.map(|one| (one.name.as_str(), one.line));
            types
                .chain(methods)
                .map(move |(name, line)| (path, name, line))
        })
    });
    let (path, _, line) = only_one(declared.filter(|(_, declared, _)| *declared == name))?;
    Some((path.clone(), Some(line)))
}

fn only_one<T>(mut all: impl Iterator<Item = T>) -> Option<T> {
    let first = all.next()?;
    all.next().is_none().then_some(first)
}
