use std::path::Path;

use globset::GlobSet;
use include_dir::{Dir, include_dir};
use serde::Deserialize;
use thiserror::Error;
use tree_sitter::{Query, QueryError};

use crate::settings::read_exact_file_patterns;

static LANGUAGE_FILES: Dir = include_dir!("$CARGO_MANIFEST_DIR/languages");
const DESCRIPTION_FILE: &str = "language.json";
/// The names a symbols query can use, which `symbols.rs` reads. A name with a dot is a part of the whole.
const SYMBOL_CAPTURES: [&str; 14] = [
    "type",
    "type.name",
    "constant.name",
    "child.name",
    "child.parent",
    "variable.name",
    "variable.type",
    "method",
    "method.name",
    "call.name",
    "call.new",
    "mention",
    "type.addition",
    "call.receiver",
];
/// What the quiet queries call the code they find.
const QUIET_CAPTURE: &str = "quiet";

#[derive(Debug, Error)]
pub enum LanguageError {
    #[error("language file {0} is missing or not UTF-8")]
    MissingFile(String),
    #[error("{0} is not a valid language description: {1}")]
    InvalidDescription(String, #[source] serde_json::Error),
    #[error("{0} asks for the unknown grammar {1}")]
    UnknownGrammar(String, String),
    #[error("the queries of {0} have the unknown name @{1}")]
    UnknownCapture(String, String),
    #[error("the queries of {0} are not valid: {1}")]
    InvalidQuery(String, #[source] QueryError),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Description {
    grammar: String,
    /// Languages in one family can call each other directly.
    family: String,
    file_extensions: Vec<String>,
    /// Paths from the `languages` folder, so languages can share a query.
    queries: Vec<String>,
    /// Finds comments, imports and other code that does nothing.
    quiet_query: String,
    /// Whether a capitalised name that isn't declared here can be taken for a library type.
    types_start_uppercase: bool,
    /// Whether a capitalised name after a dot can be a property too.
    properties_start_uppercase: bool,
    /// Words for the object a method runs on, such as `this`.
    own_object_words: Vec<String>,
    /// How every constructor is called. Null when it has the name of its type.
    constructor_name: Option<String>,
    /// Types that say nothing about a variable, such as the last part of `User | null`.
    empty_types: Vec<String>,
    /// How generated methods start that only read or write a field. Empty when there are none.
    accessor_prefixes: Vec<String>,
    /// Patterns for files with tests, or with something only tests use.
    #[serde(deserialize_with = "read_exact_file_patterns")]
    test_files: GlobSet,
}

pub struct Language {
    pub(crate) grammar: tree_sitter::Language,
    pub(crate) query: Query,
    pub(crate) quiet_query: Query,
    pub(crate) family: String,
    pub(crate) types_start_uppercase: bool,
    pub(crate) properties_start_uppercase: bool,
    pub(crate) own_object_words: Vec<String>,
    pub(crate) constructor_name: Option<String>,
    pub(crate) empty_types: Vec<String>,
    pub(crate) accessor_prefixes: Vec<String>,
    pub(crate) test_files: GlobSet,
    file_extensions: Vec<String>,
}

/// Every language described in the `languages` folder.
pub struct Languages(Vec<Language>);

impl Languages {
    pub fn load() -> Result<Self, LanguageError> {
        LANGUAGE_FILES
            .dirs()
            .map(|folder| Language::load(&folder.path().join(DESCRIPTION_FILE)))
            .collect::<Result<_, _>>()
            .map(Self)
    }

    pub fn for_file(&self, path: &Path) -> Option<&Language> {
        let extension = path.extension()?.to_str()?;
        self.0
            .iter()
            .find(|language| language.file_extensions.iter().any(|own| own == extension))
    }
}

impl Language {
    fn load(description_path: &Path) -> Result<Self, LanguageError> {
        let shown_path = description_path.display().to_string();
        let description: Description = serde_json::from_str(read_file(description_path)?)
            .map_err(|error| LanguageError::InvalidDescription(shown_path.clone(), error))?;
        let grammar = find_grammar(&description.grammar).ok_or_else(|| {
            LanguageError::UnknownGrammar(shown_path.clone(), description.grammar.clone())
        })?;
        let query_text = description
            .queries
            .iter()
            .map(|path| read_file(Path::new(path)))
            .collect::<Result<Vec<_>, _>>()?
            .join("\n");
        let read_query = |text: &str, known_captures: &[&str]| {
            let query = Query::new(&grammar, text)
                .map_err(|error| LanguageError::InvalidQuery(shown_path.clone(), error))?;
            match find_unknown_capture(&query, known_captures) {
                Some(name) => Err(LanguageError::UnknownCapture(shown_path.clone(), name)),
                None => Ok(query),
            }
        };
        let query = read_query(&query_text, &SYMBOL_CAPTURES)?;
        let quiet_text = read_file(Path::new(&description.quiet_query))?;
        let quiet_query = read_query(quiet_text, &[QUIET_CAPTURE])?;

        Ok(Self {
            grammar,
            query,
            quiet_query,
            family: description.family,
            types_start_uppercase: description.types_start_uppercase,
            properties_start_uppercase: description.properties_start_uppercase,
            own_object_words: description.own_object_words,
            constructor_name: description.constructor_name,
            empty_types: description.empty_types,
            accessor_prefixes: description.accessor_prefixes,
            test_files: description.test_files,
            file_extensions: description.file_extensions,
        })
    }
}

/// A mistyped name would otherwise find nothing, without any error.
fn find_unknown_capture(query: &Query, known: &[&str]) -> Option<String> {
    let mut names = query.capture_names().iter();
    names
        .find(|name| !known.contains(name))
        .map(|name| (*name).to_owned())
}

fn read_file(path: &Path) -> Result<&'static str, LanguageError> {
    LANGUAGE_FILES
        .get_file(path)
        .and_then(|file| file.contents_utf8())
        .ok_or_else(|| LanguageError::MissingFile(path.display().to_string()))
}

/// Parsers are compiled in, so this is the one place that names them.
fn find_grammar(name: &str) -> Option<tree_sitter::Language> {
    let grammar = match name {
        "java" => tree_sitter_java::LANGUAGE,
        "typescript" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        "tsx" => tree_sitter_typescript::LANGUAGE_TSX,
        "csharp" => tree_sitter_c_sharp::LANGUAGE,
        "rust" => tree_sitter_rust::LANGUAGE,
        _ => return None,
    };
    Some(grammar.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_a_mistyped_name_in_a_query() {
        let grammar = find_grammar("java").unwrap();
        let query = Query::new(&grammar, "(identifier) @methd.name").unwrap();

        let unknown = find_unknown_capture(&query, &SYMBOL_CAPTURES);

        assert_eq!(unknown.as_deref(), Some("methd.name"));
    }
}
