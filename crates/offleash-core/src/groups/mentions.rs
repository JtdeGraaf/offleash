//! Finds out which changed files use each other, by the names in them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::changes::FileChange;
use crate::groups::changed_file::{ChangedFile, FileKind};
use crate::index::Index;
use crate::patch::{LineKind, Patch};
use crate::settings::{DatabaseScripts, GroupingSettings, MentionSettings};

/// Who uses whom among the changed files, by their number in the list.
#[derive(Default)]
pub(super) struct Mentions {
    /// How strongly.
    links: BTreeMap<(usize, usize), f64>,
    /// The code file with the class a database script is about.
    pub class_of_script: HashMap<usize, usize>,
}

impl Mentions {
    pub fn find(
        files: &[ChangedFile],
        changes: &[&FileChange],
        is_quiet: &[bool],
        index: &Index,
        settings: &GroupingSettings,
    ) -> Self {
        let (names, scripts) = (&settings.mentions, &settings.database_scripts);
        let mut mentions = Self::default();
        let declared_in = find_declared_names(files, index, names);
        mentions.add_names(files, &declared_in, names);
        mentions.add_calls(files, changes, &declared_in, index, names);
        mentions.add_tables(files, changes, is_quiet, index, scripts);
        mentions
    }

    pub fn strength(&self, from: usize, to: usize) -> f64 {
        self.links.get(&(from, to)).copied().unwrap_or_default()
    }

    pub fn all(&self) -> impl Iterator<Item = ((usize, usize), f64)> {
        self.links.iter().map(|(pair, strength)| (*pair, *strength))
    }

    fn add(&mut self, from: usize, to: usize, weight: f64) {
        *self.links.entry((from, to)).or_default() += weight;
    }

    fn add_names(
        &mut self,
        files: &[ChangedFile],
        declared_in: &HashMap<&str, BTreeSet<usize>>,
        settings: &MentionSettings,
    ) {
        let mut mentioned_in: HashMap<&str, HashSet<usize>> = HashMap::new();
        for (number, file) in files.iter().enumerate() {
            for word in file
                .words
                .iter()
                .filter(|word| declared_in.contains_key(*word))
            {
                mentioned_in.entry(word).or_default().insert(number);
            }
        }
        for (from, file) in files.iter().enumerate() {
            if file.kind == FileKind::Generated {
                continue;
            }
            // Always in the same order, because adding decimals in another one gives another sum.
            let words: BTreeSet<&&str> = file.words.union(&file.changed_words).collect();
            for word in words {
                let Some(owners) = declared_in.get(word) else {
                    continue;
                };
                if owners.contains(&from) || owners.len() > settings.most_declaring_files {
                    continue;
                }
                let users = mentioned_in.get(word).map_or(0, |users| {
                    users.iter().filter(|user| !owners.contains(user)).count()
                });
                let weight = if file.changed_words.contains(word) {
                    1.
                } else {
                    settings.weight_in_unchanged_code
                };
                for &owner in owners {
                    if can_mention(file, &files[owner]) {
                        self.add(from, owner, weight / (users.max(1) as f64).sqrt());
                    }
                }
            }
        }
    }

    /// Calls whose name says too little by itself, but that surely go to a changed file.
    fn add_calls(
        &mut self,
        files: &[ChangedFile],
        changes: &[&FileChange],
        declared_in: &HashMap<&str, BTreeSet<usize>>,
        index: &Index,
        settings: &MentionSettings,
    ) {
        let number_of: HashMap<&str, usize> = files
            .iter()
            .enumerate()
            .map(|(number, file)| (file.path, number))
            .collect();
        for (from, file) in files.iter().enumerate() {
            if file.kind == FileKind::Generated {
                continue;
            }
            let patch = Patch::read(&changes[from].patch);
            let added: HashSet<usize> = patch
                .changed_lines()
                .filter(|line| line.kind == LineKind::Added)
                .map(|line| line.new)
                .collect();
            let calls = index
                .files()
                .get(file.path)
                .map_or(&[][..], |symbols| &symbols.calls);
            let mut seen = HashSet::new();
            for call in calls {
                if declared_in.contains_key(call.name.as_str()) {
                    continue;
                }
                let target = index
                    .find_sure_definition(file.path, call)
                    .and_then(|place| number_of.get(place.path.as_str()).copied());
                let Some(to) = target.filter(|&to| to != from) else {
                    continue;
                };
                let is_generated = files[to].kind == FileKind::Generated;
                if !is_generated && seen.insert((to, call.name.as_str())) {
                    let weight = if added.contains(&call.line) {
                        1.
                    } else {
                        settings.weight_in_unchanged_code
                    };
                    self.add(from, to, weight);
                }
            }
        }
    }

    /// A database script goes with the class named like its table: `shared_viewers` and `SharedViewer`.
    fn add_tables(
        &mut self,
        files: &[ChangedFile],
        changes: &[&FileChange],
        is_quiet: &[bool],
        index: &Index,
        settings: &DatabaseScripts,
    ) {
        let mut class_files: HashMap<String, BTreeSet<usize>> = HashMap::new();
        for (number, file) in files.iter().enumerate() {
            if !file.is_code() || is_quiet[number] {
                continue;
            }
            let types = index.files().get(file.path).into_iter();
            for declared in types.flat_map(|symbols| &symbols.types) {
                class_files
                    .entry(as_table_name(&declared.name))
                    .or_default()
                    .insert(number);
            }
        }
        for (script, file) in files.iter().enumerate() {
            if !settings.files.is_match(file.path) {
                continue;
            }
            let mut times_named: BTreeMap<usize, usize> = BTreeMap::new();
            let patch = Patch::read(&changes[script].patch);
            for line in patch.lines().filter(|line| line.kind != LineKind::Removed) {
                let code = line
                    .code()
                    .split(settings.comment_start.as_str())
                    .next()
                    .unwrap_or_default();
                for found in settings.table_pattern.captures_iter(code) {
                    let table = as_table_name(&found[1]);
                    for &class_file in class_files.get(&table).into_iter().flatten() {
                        *times_named.entry(class_file).or_default() += 1;
                        self.add(class_file, script, settings.weight_of_table);
                    }
                }
            }
            let most_named = times_named.into_iter().max_by_key(|(_, times)| *times);
            if let Some((class_file, _)) = most_named {
                self.class_of_script.insert(script, class_file);
            }
        }
    }
}

/// Which changed files declare each name that is telling enough to search for.
fn find_declared_names<'a>(
    files: &[ChangedFile<'a>],
    index: &'a Index,
    settings: &MentionSettings,
) -> HashMap<&'a str, BTreeSet<usize>> {
    let mut declared_in: HashMap<&str, BTreeSet<usize>> = HashMap::new();
    for (number, file) in files.iter().enumerate() {
        if file.kind == FileKind::Generated {
            continue;
        }
        let mut names: Vec<&str> = Vec::new();
        if let Some(symbols) = index.files().get(file.path) {
            names.extend(symbols.types.iter().map(|declared| declared.name.as_str()));
            names.extend(symbols.constants.iter().map(String::as_str));
            let functions = symbols
                .methods
                .iter()
                .filter(|method| method.owner.is_none());
            names.extend(functions.map(|function| function.name.as_str()));
        }
        if matches!(file.kind, FileKind::Code | FileKind::BesideCode) {
            names.push(file.stem());
        }
        for name in names
            .into_iter()
            .filter(|name| is_telling(name, settings.shortest_name))
        {
            declared_in.entry(name).or_default().insert(number);
        }
    }
    declared_in
}

/// Plain words like `close` are in every file and prove nothing.
fn is_telling(name: &str, shortest: usize) -> bool {
    let starts_uppercase = name.starts_with(char::is_uppercase);
    let has_more_words = name.contains('_') || name.chars().skip(1).any(char::is_uppercase);
    name.len() >= shortest && (starts_uppercase || has_more_words)
}

/// Code only names code in its own language family. What is beside code can go with any.
fn can_mention(file: &ChangedFile, other: &ChangedFile) -> bool {
    let is_beside = |file: &ChangedFile| file.kind == FileKind::BesideCode;
    file.family == other.family || is_beside(file) || is_beside(other)
}

fn as_table_name(name: &str) -> String {
    let flat = name.replace('_', "").to_lowercase();
    flat.strip_suffix('s').unwrap_or(&flat).to_owned()
}
