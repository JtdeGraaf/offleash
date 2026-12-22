use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::ops::Range;
use std::path::Path;

use rayon::prelude::*;

use crate::git::{GitError, read_git};
use crate::language::Languages;
use crate::symbols::{Call, Method, Receiver, Symbols, read_symbols};

/// Somewhere in the repository. The path is relative to its root, the line counts from 1.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub path: String,
    pub line: usize,
}

/// Knows by name which files declare and call what, and works out which method a call goes to.
pub struct Index {
    languages: Languages,
    files: BTreeMap<String, Symbols>,
    declared_in: HashMap<String, BTreeSet<String>>,
    called_in: HashMap<String, BTreeSet<String>>,
}

impl Index {
    pub fn new(languages: Languages) -> Self {
        Self {
            languages,
            files: BTreeMap::new(),
            declared_in: HashMap::new(),
            called_in: HashMap::new(),
        }
    }

    /// Reads every file git knows or would add, so ignored folders stay out.
    pub fn of_repository(root: &Path, languages: Languages) -> Result<Self, GitError> {
        let listing = read_git(
            root,
            &[
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ],
        )?;
        let paths: BTreeSet<&str> = listing.split_terminator('\0').collect();
        let read_files: Vec<(&str, Symbols)> = paths
            .into_par_iter()
            .filter_map(|path| {
                let language = languages.for_file(Path::new(path))?;
                // Git still lists a file that was deleted but not committed.
                let content = fs::read(root.join(path)).ok()?;
                let source = String::from_utf8_lossy(&content);
                Some((path, read_symbols(language, &source)))
            })
            .collect();

        let mut index = Self::new(languages);
        for (path, symbols) in read_files {
            index.insert(path, symbols);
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
    }

    pub fn files(&self) -> &BTreeMap<String, Symbols> {
        &self.files
    }

    /// The columns of the name at a position, when there is somewhere to go from it.
    pub fn find_link(&self, path: &str, line: usize, column: usize) -> Option<Range<usize>> {
        match self.name_at(path, line, column)? {
            Name::Called(call) if self.find_definitions(path, call).is_empty() => None,
            name => Some(name.columns()),
        }
    }

    /// Where the name at a position leads: from a call to its method, from a method to its callers.
    pub fn follow_link(&self, path: &str, line: usize, column: usize) -> Vec<Place> {
        match self.name_at(path, line, column) {
            Some(Name::Called(call)) => self.find_definitions(path, call),
            Some(Name::Declared(method)) => self.find_callers(path, method),
            None => Vec::new(),
        }
    }

    fn name_at(&self, path: &str, line: usize, column: usize) -> Option<Name<'_>> {
        let symbols = self.files.get(path)?;
        let calls = symbols.calls.iter().filter(|call| call.line == line);
        let methods = symbols.methods.iter().filter(|method| method.line == line);
        calls
            .map(Name::Called)
            .chain(methods.map(Name::Declared))
            .find(|name| name.columns().contains(&column))
    }

    /// Where the called method may be. More than one place means the name alone can't decide.
    /// Empty when it is not in this repository.
    pub fn find_definitions(&self, path: &str, call: &Call) -> Vec<Place> {
        let mut places = self.find_places(path, call);
        places.retain(|place| self.can_call(path, &place.path));
        places
    }

    fn can_call(&self, from: &str, to: &str) -> bool {
        let family_of = |path: &str| {
            self.languages
                .for_file(Path::new(path))
                .map(|language| language.family.as_str())
        };
        family_of(from) == family_of(to)
    }

    fn find_places(&self, path: &str, call: &Call) -> Vec<Place> {
        let Some(symbols) = self.files.get(path) else {
            return Vec::new();
        };

        let same_name = self.methods_where(&call.name, |_| true);
        match &call.receiver {
            Receiver::NewObject => {
                let constructors = self.methods_owned_by(&call.name, &call.name);
                if constructors.is_empty() {
                    self.find_type(&call.name)
                } else {
                    constructors
                }
            }
            Receiver::OwnObject => self.on_own_object(path, symbols, call, same_name),
            Receiver::Named(receiver) => self.on_named(path, symbols, call, receiver, same_name),
            Receiver::Expression => same_name,
        }
    }

    /// The calls that may go to a method: every one that has it among its definitions.
    pub fn find_callers(&self, path: &str, method: &Method) -> Vec<Place> {
        let wanted = Place {
            path: path.to_owned(),
            line: method.line,
        };
        self.called_in
            .get(&method.name)
            .into_iter()
            .flatten()
            .flat_map(|calling_path| {
                self.files[calling_path]
                    .calls
                    .iter()
                    .filter(|call| call.name == method.name)
                    .filter(|call| self.find_definitions(calling_path, call).contains(&wanted))
                    .map(|call| Place {
                        path: calling_path.clone(),
                        line: call.line,
                    })
            })
            .collect()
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
            let own_methods = self.methods_owned_by(own_type, &call.name);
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
    ) -> Vec<Place> {
        let last_name = receiver.rsplit(['.', ':']).next().unwrap_or(receiver);
        let mut types: Vec<&str> = symbols
            .variables
            .iter()
            .filter(|variable| variable.name == last_name)
            .map(|variable| variable.type_name.as_str())
            .collect();
        types.push(last_name);
        types.retain(|name| !self.find_type(name).is_empty());
        let is_typed = symbols
            .variables
            .iter()
            .any(|variable| variable.name == last_name);
        let is_library_type = last_name.starts_with(char::is_uppercase)
            && self
                .languages
                .for_file(Path::new(path))
                .is_some_and(|language| language.types_start_uppercase);
        if types.is_empty() {
            return if is_typed || is_library_type {
                Vec::new()
            } else {
                same_name
            };
        }

        let on_type = self.methods_where(&call.name, |method| {
            method
                .owner
                .as_deref()
                .is_some_and(|owner| types.contains(&owner))
        });
        if !on_type.is_empty() {
            return on_type;
        }
        let fields = self.fields_behind(path, &types, &call.name);
        if fields.is_empty() { same_name } else { fields }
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
        self.declared_in
            .get(name)
            .into_iter()
            .flatten()
            .flat_map(|path| {
                self.files[path]
                    .types
                    .iter()
                    .filter(|declared| declared.name == name)
                    .map(|declared| Place {
                        path: path.clone(),
                        line: declared.line,
                    })
            })
            .collect()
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

    fn insert(&mut self, path: &str, symbols: Symbols) {
        for name in declared_names(&symbols) {
            remember(&mut self.declared_in, name, path);
        }
        for call in &symbols.calls {
            remember(&mut self.called_in, &call.name, path);
        }
        self.files.insert(path.to_owned(), symbols);
    }
}

enum Name<'a> {
    Called(&'a Call),
    Declared(&'a Method),
}

impl Name<'_> {
    fn columns(&self) -> Range<usize> {
        let (start, name) = match self {
            Name::Called(call) => (call.column, &call.name),
            Name::Declared(method) => (method.column, &method.name),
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
