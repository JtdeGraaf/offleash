//! What a change is about: the types and methods that are new, changed or gone.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use rayon::prelude::*;

use crate::changes::FileChange;
use crate::comments::Side;
use crate::index::Index;
use crate::language::Language;
use crate::moved::MovedCode;
use crate::patch::{LineKind, Patch, PatchLine, leave_out_spaces};
use crate::settings::Settings;
use crate::symbols::{Method, Type, read_symbols};

/// A type or method the change did something to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    /// As it is written, without its body.
    pub code: String,
    pub fate: Fate,
    /// Of the name. In the old code for one that is gone.
    pub line: usize,
    /// Without comments and empty lines.
    pub changed_lines: usize,
    pub is_type: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    New,
    Changed,
    Gone,
    /// From this file.
    Moved(String),
}

impl Declaration {
    pub fn side(&self) -> Side {
        match self.fate {
            Fate::Gone => Side::Old,
            Fate::New | Fate::Changed | Fate::Moved(_) => Side::New,
        }
    }
}

/// By path. Tests and generated files are left out, and files in which nothing with a name changed.
pub fn outline_changes(
    index: &Index,
    changes: &[FileChange],
    settings: &Settings,
) -> HashMap<String, Vec<Declaration>> {
    let to_read = changes.par_iter().filter_map(|change| {
        let is_wanted = !change.is_generated && !index.is_test_file(&change.path);
        let language = index.language_of(&change.path).filter(|_| is_wanted)?;
        let found = outline_file(language, &change.patch, &settings.comment_starts);
        (!found.is_empty()).then(|| (change.path.clone(), found))
    });
    to_read.collect()
}

/// Code that went to another place is told once, instead of as gone there and new here.
pub fn join_moved(outline: &mut HashMap<String, Vec<Declaration>>, moved: &[MovedCode]) {
    for code in moved {
        for piece in &code.pieces {
            let find = |path: &String, fate: Fate, first: usize| -> Vec<Declaration> {
                let declared = outline.get(path).into_iter().flatten();
                let lines = first..first + piece.count;
                let here = declared.filter(|one| one.fate == fate && lines.contains(&one.line));
                here.cloned().collect()
            };
            let gone = find(&code.from_path, Fate::Gone, piece.old_line);
            let new = find(&code.to_path, Fate::New, piece.new_line);
            for old in gone {
                let place = old.line - piece.old_line;
                let is_same = |one: &&Declaration| one.line - piece.new_line == place;
                let Some(now) = new.iter().find(is_same) else {
                    continue;
                };
                if let Some(from) = outline.get_mut(&code.from_path) {
                    from.retain(|one| *one != old);
                }
                let to = outline.get_mut(&code.to_path).into_iter().flatten();
                for one in to.filter(|one| *one == now) {
                    one.fate = Fate::Moved(code.from_path.clone());
                }
            }
        }
    }
}

/// The ones that say most, in the order they were in: types that came or went, then the methods in
/// which most changed.
pub fn pick_telling<T>(
    mut declarations: Vec<T>,
    most: usize,
    as_declaration: impl Fn(&T) -> &Declaration,
) -> Vec<T> {
    let mut order: Vec<usize> = (0..declarations.len()).collect();
    order.sort_by_key(|&number| {
        let declaration = as_declaration(&declarations[number]);
        let rank = match (declaration.is_type, &declaration.fate) {
            // Nothing new to read.
            (_, Fate::Moved(_)) => 3,
            (true, Fate::New | Fate::Gone) => 0,
            (false, _) => 1,
            // Only something small, such as a field.
            (true, Fate::Changed) => 2,
        };
        (rank, Reverse(declaration.changed_lines))
    });
    let picked: HashSet<usize> = order.into_iter().take(most).collect();
    let mut number = 0..;
    declarations.retain(|_| number.next().is_some_and(|number| picked.contains(&number)));
    declarations
}

/// In the order of the file, with what is gone at the end.
fn outline_file(language: &Language, patch: &str, comment_starts: &[String]) -> Vec<Declaration> {
    let without_spaces = leave_out_spaces(patch);
    let patch = Patch::read(
        without_spaces
            .as_ref()
            .map_or(patch, |without| &without.patch),
    );
    let is_telling = |line: &&PatchLine| {
        let code = line.code().trim();
        !code.is_empty() && !comment_starts.iter().any(|start| code.starts_with(start))
    };
    let changed = |kind: LineKind| {
        let lines = patch.changed_lines().filter(move |line| line.kind == kind);
        lines.filter(is_telling)
    };

    let mut before = Code::new(language, &patch, LineKind::Added, |line| line.old);
    let mut now = Code::new(language, &patch, LineKind::Removed, |line| line.new);
    before.count(changed(LineKind::Removed).map(|line| line.old));
    now.count(changed(LineKind::Added).map(|line| line.new));

    let still_there = now.pair_with(&before, &patch);
    for (number, name) in now.names.iter_mut().enumerate() {
        if let Some(old) = still_there[number] {
            name.changed_lines += before.names[old].changed_lines;
        }
    }
    let kept: HashSet<usize> = still_there.iter().copied().flatten().collect();
    let gone = (0..before.names.len()).filter(|number| !kept.contains(number));
    let gone_types: HashSet<&str> = gone
        .clone()
        .map(|number| &before.names[number])
        .filter(|name| name.is_type)
        .map(|name| name.name.as_str())
        .collect();
    // Its methods went with it.
    let is_told = |number: &usize| {
        let owner = before.names[*number].owner.as_deref();
        !owner.is_some_and(|owner| gone_types.contains(owner))
    };
    let gone = gone
        .filter(is_told)
        .filter_map(|number| before.declare(number, Fate::Gone));
    let here = still_there
        .into_iter()
        .enumerate()
        .filter_map(|(number, old)| {
            let fate = old.map_or(Fate::New, |_| Fate::Changed);
            now.declare(number, fate)
        });
    here.chain(gone).collect()
}

/// One side of a change.
struct Code {
    /// Lines the patch doesn't have are empty, so every line keeps its number.
    lines: Vec<String>,
    /// In the order of the file.
    names: Vec<Name>,
}

/// A type or method.
struct Name {
    name: String,
    owner: Option<String>,
    first_line: usize,
    line: usize,
    /// Where its code ends. For a type only its own line is known.
    last_line: usize,
    is_type: bool,
    changed_lines: usize,
}

impl Code {
    fn new(
        language: &Language,
        patch: &Patch,
        other_side: LineKind,
        number_of: impl Fn(&PatchLine) -> usize,
    ) -> Self {
        let mut lines: Vec<String> = Vec::new();
        for line in patch.lines().filter(|line| line.kind != other_side) {
            lines.resize(number_of(line) - 1, String::new());
            lines.push(line.code().trim_end().to_owned());
        }
        let symbols = read_symbols(language, &lines.join("\n"));
        let methods = symbols.methods.into_iter().map(Name::from);
        let mut names: Vec<Name> = symbols.types.into_iter().map(Name::from).collect();
        names.extend(methods);
        names.sort_by_key(|name| name.line);
        Self { lines, names }
    }

    /// A line counts for the method it is in, and otherwise for the type above it.
    fn count(&mut self, changed: impl Iterator<Item = usize>) {
        for line in changed {
            let above = || {
                let names = self.names.iter().enumerate().rev();
                names.filter(move |(_, name)| name.first_line <= line)
            };
            let method = above().find(|(_, name)| !name.is_type && line <= name.last_line);
            let owner = method.or_else(|| above().find(|(_, name)| name.is_type));
            if let Some((number, _)) = owner {
                self.names[number].changed_lines += 1;
            }
        }
    }

    /// For each name the one it was before. Null for a new one.
    fn pair_with(&self, before: &Self, patch: &Patch) -> Vec<Option<usize>> {
        let same = patch.lines().filter(|line| line.kind == LineKind::Same);
        let old_lines: HashMap<usize, usize> = same.map(|line| (line.new, line.old)).collect();
        let mut free: Vec<bool> = vec![true; before.names.len()];
        let mut find = |name: &Name, accepts: &dyn Fn(&Name) -> bool| {
            let found = before.names.iter().enumerate().position(|(number, old)| {
                let is_same = old.name == name.name && old.is_type == name.is_type;
                free[number] && is_same && old.owner == name.owner && accepts(old)
            })?;
            free[found] = false;
            Some(found)
        };
        // Two methods can have the same name, so first the ones that stayed on their line.
        let mut pairs: Vec<Option<usize>> = Vec::new();
        for name in &self.names {
            let old_line = old_lines.get(&name.line);
            pairs.push(old_line.and_then(|line| find(name, &|old| old.line == *line)));
        }
        for (name, pair) in self.names.iter().zip(&mut pairs) {
            if pair.is_none() {
                *pair = find(name, &|_| true);
            }
        }
        pairs
    }

    /// Null when there is nothing to tell about it.
    fn declare(&self, number: usize, fate: Fate) -> Option<Declaration> {
        let name = &self.names[number];
        // A method inside another one is part of its code.
        let is_inside = self.names.iter().any(|other| {
            let is_around =
                other.first_line <= name.first_line && name.last_line <= other.last_line;
            !other.is_type && is_around && !std::ptr::eq(other, name)
        });
        // Some languages open a type more than once, such as Rust with `impl`.
        let mut above = self.names[..number].iter();
        let is_told_above =
            name.is_type && above.any(|other| other.is_type && other.name == name.name);
        let is_part_of_other = is_told_above || (is_inside && fate != Fate::Changed);
        if name.changed_lines == 0 || is_part_of_other {
            return None;
        }
        Some(Declaration {
            code: self.signature(name),
            fate,
            line: name.line,
            changed_lines: name.changed_lines,
            is_type: name.is_type,
        })
    }

    /// On one line, also when its parameters are not.
    fn signature(&self, name: &Name) -> String {
        let mut code = String::new();
        for line in &self.lines[name.line - 1..] {
            let line = line.trim();
            if !(code.is_empty() || code.ends_with('(') || line.starts_with(')')) {
                code.push(' ');
            }
            code.push_str(line);
            if code.matches('(').count() <= code.matches(')').count() {
                break;
            }
        }
        let start = code.trim_end_matches([' ', '{', ';']);
        start.replace(",)", ")")
    }
}

impl From<Type> for Name {
    fn from(found: Type) -> Self {
        Self {
            name: found.name,
            owner: None,
            first_line: found.line,
            line: found.line,
            last_line: found.line,
            is_type: true,
            changed_lines: 0,
        }
    }
}

impl From<Method> for Name {
    fn from(found: Method) -> Self {
        Self {
            name: found.name,
            owner: found.owner,
            first_line: found.first_line,
            line: found.line,
            last_line: found.last_line,
            is_type: false,
            changed_lines: 0,
        }
    }
}
