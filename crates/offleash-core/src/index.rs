use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use crate::language::Languages;
use crate::symbols::{Call, Method, Receiver, Symbols, read_symbols};

/// Somewhere in the repository. The path is relative to its root, the line counts from 1.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub path: String,
    pub line: usize,
}

/// Knows by name which files declare what, and works out which method a call goes to.
pub struct Index {
    languages: Languages,
    files: BTreeMap<String, Symbols>,
    declared_in: HashMap<String, BTreeSet<String>>,
}

impl Index {
    pub fn new(languages: Languages) -> Self {
        Self {
            languages,
            files: BTreeMap::new(),
            declared_in: HashMap::new(),
        }
    }

    pub fn add_file(&mut self, path: &str, source: &str) {
        if let Some(language) = self.languages.for_file(Path::new(path)) {
            let symbols = read_symbols(language, source);
            self.insert(path, symbols);
        }
    }

    pub fn files(&self) -> &BTreeMap<String, Symbols> {
        &self.files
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
        same_name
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
        self.files.insert(path.to_owned(), symbols);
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
