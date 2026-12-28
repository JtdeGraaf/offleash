use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use rayon::prelude::*;

use crate::disk::read_from_disk;
use crate::files::list_files;
use crate::git::GitError;
use crate::language::{Language, Languages};
use crate::symbols::{
    Call, Inheritance, Mention, Method, Receiver, Symbols, Type, Variable, read_symbols,
};
use crate::version::Version;

/// Somewhere in the repository. The path is relative to its root, the line counts from 1.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub path: String,
    pub line: usize,
}

/// Knows by name which files declare and call what, and works out which method a call goes to.
#[derive(Clone)]
pub struct Index {
    languages: Arc<Languages>,
    files: BTreeMap<String, Symbols>,
    declared_in: HashMap<String, BTreeSet<String>>,
    called_in: HashMap<String, BTreeSet<String>>,
    /// Names that can be one of a type.
    mentioned_in: HashMap<String, BTreeSet<String>>,
    /// Where types extend or implement a type, by its name.
    inherited_in: HashMap<String, BTreeSet<String>>,
}

/// What changed in the code since the index last saw it, read and ready to take over.
pub struct IndexUpdate {
    /// Files, and folders with everything in them.
    gone: Vec<String>,
    files: Vec<(String, Symbols)>,
}

/// What a name leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub places: Vec<Place>,
    /// Only the name fits, so it can be something else.
    pub is_guess: bool,
}

impl Target {
    fn sure(places: Vec<Place>) -> Self {
        Self {
            places,
            is_guess: false,
        }
    }

    fn guess(places: Vec<Place>) -> Self {
        Self {
            places,
            is_guess: true,
        }
    }
}

impl Index {
    pub fn new(languages: impl Into<Arc<Languages>>) -> Self {
        Self {
            languages: languages.into(),
            files: BTreeMap::new(),
            declared_in: HashMap::new(),
            called_in: HashMap::new(),
            mentioned_in: HashMap::new(),
            inherited_in: HashMap::new(),
        }
    }

    /// Reads every file git knows or would add, so ignored folders stay out.
    pub fn of_repository(
        root: &Path,
        version: &Version,
        languages: impl Into<Arc<Languages>>,
    ) -> Result<Self, GitError> {
        let languages = languages.into();
        let mut paths = version.list_files(root)?;
        paths.retain(|path| languages.for_file(Path::new(path)).is_some());
        let read_files: Vec<(String, Symbols)> = version
            .read_files(root, paths)?
            .into_par_iter()
            .filter_map(|(path, content)| {
                let language = languages.for_file(Path::new(&path))?;
                let symbols = read_symbols(language, &String::from_utf8_lossy(&content));
                Some((path, symbols))
            })
            .collect();

        let mut index = Self::new(languages);
        for (path, symbols) in read_files {
            index.insert(&path, symbols);
        }
        Ok(index)
    }

    pub fn update_file(&mut self, path: &str, source: &str) {
        self.remove_file(path);
        if let Some(language) = self.languages.for_file(Path::new(path)) {
            let symbols = read_symbols(language, source);
            self.insert(path, symbols);
        }
    }

    pub fn languages(&self) -> Arc<Languages> {
        self.languages.clone()
    }

    pub fn take_over(&mut self, update: IndexUpdate) {
        for gone in &update.gone {
            let folder = format!("{gone}/");
            let in_folder: Vec<String> = self
                .files
                .range(folder.clone()..)
                .map(|(path, _)| path)
                .take_while(|path| path.starts_with(&folder))
                .cloned()
                .collect();
            self.remove_file(gone);
            for path in in_folder {
                self.remove_file(&path);
            }
        }
        for (path, symbols) in update.files {
            self.remove_file(&path);
            self.insert(&path, symbols);
        }
    }

    pub fn remove_file(&mut self, path: &str) {
        let Some(symbols) = self.files.remove(path) else {
            return;
        };
        for name in declared_names(&symbols) {
            forget(&mut self.declared_in, name, path);
        }
        for call in &symbols.calls {
            forget(&mut self.called_in, &call.name, path);
        }
        for mention in &symbols.mentions {
            forget(&mut self.mentioned_in, &mention.name, path);
        }
        for inheritance in &symbols.inheritances {
            forget(&mut self.inherited_in, &inheritance.parent, path);
        }
    }

    pub fn files(&self) -> &BTreeMap<String, Symbols> {
        &self.files
    }

    /// The columns of every name in a line that there is somewhere to go from.
    pub fn find_links(&self, path: &str, line: usize) -> impl Iterator<Item = Range<usize>> {
        self.names_in(path, line)
            .filter(move |name| match name {
                Name::Called(call) => !self.find_definitions(path, call).is_empty(),
                Name::Mentioned(mention) => {
                    !self.find_declared_type(path, &mention.name).is_empty()
                }
                Name::Declared(_) | Name::DeclaredType(_) => true,
            })
            .map(|name| name.columns())
    }

    /// Where the name at a position leads: from a call to its method and from a method to its callers, and the same for
    /// a type and where it is used.
    pub fn follow_link(&self, path: &str, line: usize, column: usize) -> Target {
        match self.name_at(path, line, column) {
            Some(Name::Called(call)) => self.find_target(path, call),
            Some(Name::Declared(method)) => Target::sure(self.find_callers(path, method)),
            Some(Name::DeclaredType(declared)) => Target::sure(self.find_mentions(path, declared)),
            Some(Name::Mentioned(mention)) => {
                Target::sure(self.find_declared_type(path, &mention.name))
            }
            None => Target::sure(Vec::new()),
        }
    }

    /// Without what only adds to it, such as an `impl`.
    fn find_declared_type(&self, from: &str, name: &str) -> Vec<Place> {
        let mut places = self.types_where(name, |declared| !declared.is_addition);
        places.retain(|place| self.can_call(from, &place.path));
        // The closest one is meant when the name is used more than once.
        if let Some(own) = places.iter().find(|place| place.path == from) {
            return vec![own.clone()];
        }
        places
    }

    /// One place for each line.
    fn find_mentions(&self, path: &str, declared: &Type) -> Vec<Place> {
        let own = Place {
            path: path.to_owned(),
            line: declared.line,
        };
        let mentioning = self.mentioned_in.get(&declared.name).into_iter().flatten();
        let places: BTreeSet<Place> = mentioning
            .filter(|from| self.find_declared_type(from, &declared.name).contains(&own))
            .flat_map(|from| {
                let mentions = self.files[from].mentions.iter();
                let mentions = mentions.filter(|mention| mention.name == declared.name);
                mentions.map(|mention| Place {
                    path: from.clone(),
                    line: mention.line,
                })
            })
            .collect();
        places.into_iter().filter(|place| *place != own).collect()
    }

    fn name_at(&self, path: &str, line: usize, column: usize) -> Option<Name<'_>> {
        self.names_in(path, line)
            .find(|name| name.columns().contains(&column))
    }

    fn names_in(&self, path: &str, line: usize) -> impl Iterator<Item = Name<'_>> {
        self.files.get(path).into_iter().flat_map(move |symbols| {
            let calls = symbols.calls.iter().filter(move |call| call.line == line);
            let methods = symbols.methods.iter();
            let methods = methods.filter(move |method| method.line == line);
            let types = symbols.types.iter();
            let types = types.filter(move |one| one.line == line && !one.is_addition);
            let mentions = symbols.mentions.iter();
            let mentions = mentions.filter(move |mention| mention.line == line);
            // The first one that fits is followed, and a new object is a call as well as a type.
            calls
                .map(Name::Called)
                .chain(methods.map(Name::Declared))
                .chain(types.map(Name::DeclaredType))
                .chain(mentions.map(Name::Mentioned))
        })
    }

    /// Where the called method may be. More than one place means the name alone can't decide.
    /// Empty when it is not in this repository.
    pub fn find_definitions(&self, path: &str, call: &Call) -> Vec<Place> {
        self.find_target(path, call).places
    }

    /// The one place a call surely goes to. Null when only its name fits, or more than one place does.
    pub fn find_sure_definition(&self, path: &str, call: &Call) -> Option<Place> {
        let target = self.find_target(path, call);
        match target.places.as_slice() {
            [place] if !target.is_guess => Some(place.clone()),
            _ => None,
        }
    }

    /// Null for a file in a language without a description.
    pub(crate) fn language_of(&self, path: &str) -> Option<&Language> {
        self.languages.for_file(Path::new(path))
    }

    fn find_target(&self, path: &str, call: &Call) -> Target {
        let mut target = self.find_places(path, call);
        target
            .places
            .retain(|place| self.can_call(path, &place.path));
        target
    }

    fn can_call(&self, from: &str, to: &str) -> bool {
        let family_of = |path: &str| {
            self.languages
                .for_file(Path::new(path))
                .map(|language| language.family.as_str())
        };
        family_of(from) == family_of(to)
    }

    fn find_places(&self, path: &str, call: &Call) -> Target {
        let Some(symbols) = self.files.get(path) else {
            return Target::sure(Vec::new());
        };

        let same_name = self.methods_where(&call.name, |_| true);
        match &call.receiver {
            Receiver::NewObject => {
                let name = self.constructor_name(path, &call.name);
                let constructors = self.methods_owned_by(&call.name, name);
                Target::sure(if constructors.is_empty() {
                    self.find_type(&call.name)
                } else {
                    constructors
                })
            }
            Receiver::OwnObject => Target::sure(self.on_own_object(path, symbols, call, same_name)),
            Receiver::Named(receiver) => self.on_named(path, symbols, call, receiver, same_name),
            Receiver::Expression => Target::guess(same_name),
        }
    }

    /// The calls that may go to a method, also through a type it is inherited from or overridden in.
    pub fn find_callers(&self, path: &str, method: &Method) -> Vec<Place> {
        let mut wanted = vec![Place {
            path: path.to_owned(),
            line: method.line,
        }];
        let constructed = method
            .owner
            .as_deref()
            .filter(|owner| self.constructor_name(path, owner) == method.name);
        // A constructor belongs to its own type only.
        if let Some(owner) = method.owner.as_deref()
            && constructed.is_none()
        {
            let related = self.all_related(owner, Self::parents_of).into_iter();
            for relative in related.chain(self.all_related(owner, Self::children_of)) {
                wanted.extend(self.methods_owned_by(&relative, &method.name));
            }
        }
        let called_name = constructed.unwrap_or(&method.name);
        self.called_in
            .get(called_name)
            .into_iter()
            .flatten()
            .flat_map(|calling_path| {
                self.files[calling_path]
                    .calls
                    .iter()
                    .filter(|call| call.name == called_name)
                    .filter(|call| {
                        self.find_definitions(calling_path, call)
                            .iter()
                            .any(|place| wanted.contains(place))
                    })
                    .map(|call| Place {
                        path: calling_path.clone(),
                        line: call.line,
                    })
            })
            .collect()
    }

    pub fn is_test_file(&self, path: &str) -> bool {
        self.languages
            .for_file(Path::new(path))
            .is_some_and(|language| language.test_files.is_match(path))
    }

    fn on_own_object(
        &self,
        path: &str,
        symbols: &Symbols,
        call: &Call,
        same_name: Vec<Place>,
    ) -> Vec<Place> {
        let own_type = call
            .caller
            .and_then(|index| symbols.methods[index].owner.as_deref());
        if let Some(own_type) = own_type {
            let own_methods = self.methods_on_types(&[own_type], &call.name);
            if !own_methods.is_empty() {
                return own_methods;
            }
        }

        let same_file: Vec<Place> = same_name
            .iter()
            .filter(|place| place.path == path)
            .cloned()
            .collect();
        if same_file.is_empty() {
            same_name
        } else {
            same_file
        }
    }

    fn on_named(
        &self,
        path: &str,
        symbols: &Symbols,
        call: &Call,
        receiver: &str,
        same_name: Vec<Place>,
    ) -> Target {
        let declared = self.declared_types(symbols, receiver);
        let types = self.known_types(&declared, receiver);
        if types.is_empty() {
            let is_from_library = (!declared.is_empty()
                && !is_only_of_other_methods(symbols, call, receiver))
                || self.is_library_type(path, symbols, receiver);
            return if is_from_library {
                Target::sure(Vec::new())
            } else {
                Target::guess(same_name)
            };
        }

        let on_type = self.methods_on_types(&types, &call.name);
        if !on_type.is_empty() {
            return Target::sure(on_type);
        }
        let fields = self.fields_behind(path, &types, &call.name);
        if fields.is_empty() {
            Target::guess(same_name)
        } else {
            Target::sure(fields)
        }
    }

    /// The types a variable is declared with, or the property at the end of names with dots between them.
    fn declared_types<'a>(&'a self, symbols: &'a Symbols, receiver: &'a str) -> Vec<&'a str> {
        let (before, last_name) = split_receiver(receiver);
        let own: Vec<&str> = symbols
            .variables
            .iter()
            .filter(|variable| variable.name == last_name)
            .map(|variable| variable.type_name.as_str())
            .collect();
        let Some(before) = before.filter(|_| own.is_empty()) else {
            return own;
        };
        let owners = self.known_types(&self.declared_types(symbols, before), before);
        let inherited = owners
            .iter()
            .flat_map(|owner| self.all_related(owner, Self::parents_of));
        let owners: BTreeSet<String> = owners
            .iter()
            .map(|owner| (*owner).to_owned())
            .chain(inherited)
            .collect();
        owners
            .iter()
            .filter_map(|owner| self.declared_in.get(owner))
            .flatten()
            .flat_map(|path| &self.files[path].variables)
            .filter(|variable| variable.name == last_name)
            .filter(|variable| {
                let owner = variable.owner.as_ref();
                owner.is_some_and(|owner| owners.contains(owner))
            })
            .map(|variable| variable.type_name.as_str())
            .collect()
    }

    /// The types from this repository a receiver can have. It can also be the name of a type itself.
    fn known_types<'a>(&self, declared: &[&'a str], receiver: &'a str) -> Vec<&'a str> {
        let (_, last_name) = split_receiver(receiver);
        let mut types: Vec<&str> = declared.iter().copied().chain([last_name]).collect();
        types.sort_unstable();
        types.dedup();
        types.retain(|name| !self.find_type(name).is_empty());
        types
    }

    fn is_library_type(&self, path: &str, symbols: &Symbols, receiver: &str) -> bool {
        let Some(language) = self.language_of(path) else {
            return false;
        };
        let (before, last_name) = split_receiver(receiver);
        if !language.types_start_uppercase || !last_name.starts_with(char::is_uppercase) {
            return false;
        }
        // `order.Lines` is a property, `System.Math` a type.
        let is_property = before.is_some_and(|before| {
            language.properties_start_uppercase
                && (!before.starts_with(char::is_uppercase)
                    || !self
                        .known_types(&self.declared_types(symbols, before), before)
                        .is_empty())
        });
        !is_property
    }

    /// Generated getters and setters are not in the source, so they lead to their field.
    fn fields_behind(&self, path: &str, types: &[&str], method_name: &str) -> Vec<Place> {
        let Some(language) = self.languages.for_file(Path::new(path)) else {
            return Vec::new();
        };
        let field_names: Vec<String> = language
            .accessor_prefixes
            .iter()
            .filter_map(|prefix| method_name.strip_prefix(prefix.as_str()))
            .map(with_lowercase_start)
            .collect();
        types
            .iter()
            .filter_map(|name| self.declared_in.get(*name))
            .flatten()
            .flat_map(|path| {
                self.files[path]
                    .variables
                    .iter()
                    .filter(|variable| field_names.contains(&variable.name))
                    .filter(|variable| {
                        variable
                            .owner
                            .as_deref()
                            .is_some_and(|owner| types.contains(&owner))
                    })
                    .map(|variable| Place {
                        path: path.clone(),
                        line: variable.line,
                    })
            })
            .take(1)
            .collect()
    }

    fn find_type(&self, name: &str) -> Vec<Place> {
        self.types_where(name, |_| true)
    }

    fn types_where(&self, name: &str, accepts: impl Fn(&Type) -> bool) -> Vec<Place> {
        self.declared_in
            .get(name)
            .into_iter()
            .flatten()
            .flat_map(|path| {
                self.files[path]
                    .types
                    .iter()
                    .filter(|declared| declared.name == name && accepts(declared))
                    .map(|declared| Place {
                        path: path.clone(),
                        line: declared.line,
                    })
            })
            .collect()
    }

    /// The method as these types have it: their own, or else the closest one they inherit.
    fn methods_on_types(&self, types: &[&str], name: &str) -> Vec<Place> {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        // Without doubles, or a type that is inherited along many ways would be looked up for each of them.
        let mut level: BTreeSet<String> = types.iter().map(|name| (*name).to_owned()).collect();
        while !level.is_empty() {
            let found: Vec<Place> = level
                .iter()
                .flat_map(|owner| self.methods_owned_by(owner, name))
                .collect();
            if !found.is_empty() {
                return found;
            }
            let parents: BTreeSet<String> = level
                .iter()
                .flat_map(|child| self.parents_of(child))
                .collect();
            seen.append(&mut level);
            level = parents.difference(&seen).cloned().collect();
        }
        Vec::new()
    }

    /// Everything reached by taking the same step again and again, without the start.
    fn all_related(&self, start: &str, step: fn(&Self, &str) -> Vec<String>) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut waiting = step(self, start);
        while let Some(name) = waiting.pop() {
            if name != start && found.insert(name.clone()) {
                waiting.extend(step(self, &name));
            }
        }
        found
    }

    fn parents_of(&self, child: &str) -> Vec<String> {
        self.inheritances_in(self.declared_in.get(child))
            .filter(|inheritance| inheritance.child == child)
            .map(|inheritance| inheritance.parent.clone())
            .collect()
    }

    fn children_of(&self, parent: &str) -> Vec<String> {
        self.inheritances_in(self.inherited_in.get(parent))
            .filter(|inheritance| inheritance.parent == parent)
            .map(|inheritance| inheritance.child.clone())
            .collect()
    }

    fn inheritances_in<'a>(
        &'a self,
        paths: Option<&'a BTreeSet<String>>,
    ) -> impl Iterator<Item = &'a Inheritance> {
        paths
            .into_iter()
            .flatten()
            .flat_map(|path| &self.files[path].inheritances)
    }

    fn constructor_name<'a>(&'a self, path: &str, type_name: &'a str) -> &'a str {
        self.language_of(path)
            .and_then(|language| language.constructor_name.as_deref())
            .unwrap_or(type_name)
    }

    fn methods_owned_by(&self, owner: &str, name: &str) -> Vec<Place> {
        self.methods_where(name, |method| method.owner.as_deref() == Some(owner))
    }

    fn methods_where(&self, name: &str, accepts: impl Fn(&Method) -> bool) -> Vec<Place> {
        self.declared_in
            .get(name)
            .into_iter()
            .flatten()
            .flat_map(|path| {
                self.files[path]
                    .methods
                    .iter()
                    .filter(|method| method.name == name && accepts(method))
                    .map(|method| Place {
                        path: path.clone(),
                        line: method.line,
                    })
            })
            .collect()
    }

    /// The first line of every type and method in a file, in order.
    pub fn declared_lines(&self, path: &str) -> Vec<usize> {
        let Some(symbols) = self.files.get(path) else {
            return Vec::new();
        };
        let types = symbols.types.iter().map(|declared| declared.line);
        let methods = symbols.methods.iter().map(|method| method.first_line);
        let mut lines: Vec<usize> = types.chain(methods).collect();
        lines.sort_unstable();
        lines.dedup();
        lines
    }

    /// Whether any file in the repository declares something with this name.
    pub fn declares(&self, name: &str) -> bool {
        self.declared_in
            .get(name)
            .is_some_and(|files| !files.is_empty())
    }

    fn insert(&mut self, path: &str, symbols: Symbols) {
        for name in declared_names(&symbols) {
            remember(&mut self.declared_in, name, path);
        }
        for call in &symbols.calls {
            remember(&mut self.called_in, &call.name, path);
        }
        for mention in &symbols.mentions {
            remember(&mut self.mentioned_in, &mention.name, path);
        }
        for inheritance in &symbols.inheritances {
            remember(&mut self.inherited_in, &inheritance.parent, path);
        }
        self.files.insert(path.to_owned(), symbols);
    }
}

impl IndexUpdate {
    /// Reads what changed on disk. A path can also be a folder that was moved or deleted.
    pub fn read(root: &Path, changed: &BTreeSet<String>, languages: &Languages) -> Self {
        let is_folder = |path: &&String| root.join(path).is_dir();
        let folders: Vec<String> = changed
            .iter()
            .filter(is_folder)
            .map(|path| format!("{path}/"))
            .collect();
        let mut paths: BTreeSet<String> = changed
            .iter()
            .filter(|path| !is_folder(path))
            .cloned()
            .collect();
        if !folders.is_empty() {
            // When git fails, the next edit in the folder still counts.
            let all_files = list_files(root).unwrap_or_default();
            paths.extend(
                all_files
                    .into_iter()
                    .filter(|path| folders.iter().any(|folder| path.starts_with(folder))),
            );
        }

        let files: Vec<(String, Symbols)> = paths
            .par_iter()
            .filter_map(|path| Some((path.clone(), read_file(root, path, languages)?)))
            .collect();
        Self {
            gone: changed.iter().cloned().collect(),
            files,
        }
    }
}

/// Whether every variable with this name is inside a method that the call is not in. Then it tells nothing about the call.
fn is_only_of_other_methods(symbols: &Symbols, call: &Call, name: &str) -> bool {
    let mut same_name = symbols
        .variables
        .iter()
        .filter(|variable| variable.name == name)
        .peekable();
    let is_elsewhere = |variable: &Variable| {
        let mut around = symbols
            .methods
            .iter()
            .filter(|method| (method.first_line..=method.last_line).contains(&variable.line))
            .peekable();
        around.peek().is_some()
            && !around.any(|method| (method.first_line..=method.last_line).contains(&call.line))
    };
    same_name.peek().is_some() && same_name.all(is_elsewhere)
}

/// The last name, and what is before it.
fn split_receiver(receiver: &str) -> (Option<&str>, &str) {
    match receiver.rsplit_once(['.', ':']) {
        // `::` is two of them, and `?.` has a question mark.
        Some((before, last_name)) => (Some(before.trim_end_matches([':', '?'])), last_name),
        None => (None, receiver),
    }
}

/// Null for a file that is gone or in a language without a description.
fn read_file(root: &Path, path: &str, languages: &Languages) -> Option<Symbols> {
    let language = languages.for_file(Path::new(path))?;
    let content = read_from_disk(root, path).ok()?;
    Some(read_symbols(language, &String::from_utf8_lossy(&content)))
}

enum Name<'a> {
    Called(&'a Call),
    Declared(&'a Method),
    DeclaredType(&'a Type),
    Mentioned(&'a Mention),
}

impl Name<'_> {
    fn columns(&self) -> Range<usize> {
        let (start, name) = match self {
            Name::Called(call) => (call.column, &call.name),
            Name::Declared(method) => (method.column, &method.name),
            Name::DeclaredType(declared) => (declared.column, &declared.name),
            Name::Mentioned(mention) => (mention.column, &mention.name),
        };
        start..start + name.len()
    }
}

fn declared_names(symbols: &Symbols) -> impl Iterator<Item = &str> {
    let types = symbols.types.iter().map(|declared| declared.name.as_str());
    let methods = symbols.methods.iter().map(|method| method.name.as_str());
    types.chain(methods)
}

fn remember(files_by_name: &mut HashMap<String, BTreeSet<String>>, name: &str, path: &str) {
    match files_by_name.get_mut(name) {
        Some(paths) if paths.contains(path) => {}
        Some(paths) => {
            paths.insert(path.to_owned());
        }
        None => {
            files_by_name.insert(name.to_owned(), BTreeSet::from([path.to_owned()]));
        }
    }
}

fn forget(files_by_name: &mut HashMap<String, BTreeSet<String>>, name: &str, path: &str) {
    if let Some(paths) = files_by_name.get_mut(name) {
        paths.remove(path);
        if paths.is_empty() {
            files_by_name.remove(name);
        }
    }
}

fn with_lowercase_start(name: &str) -> String {
    let mut characters = name.chars();
    characters.next().map_or(String::new(), |first| {
        first.to_lowercase().chain(characters).collect()
    })
}
