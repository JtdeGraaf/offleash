use std::ops::Range;

use streaming_iterator::StreamingIterator as _;
use tree_sitter::{Node, Parser, QueryCapture, QueryCursor};

use crate::language::Language;

/// What a file declares and the calls it makes. Lines count from 1.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Symbols {
    pub types: Vec<Type>,
    pub inheritances: Vec<Inheritance>,
    /// Named values other files can use.
    pub constants: Vec<String>,
    pub variables: Vec<Variable>,
    pub methods: Vec<Method>,
    pub calls: Vec<Call>,
    /// Every name that can be one of a type. Whether it is, depends on what the repository declares.
    pub mentions: Vec<Mention>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Type {
    pub name: String,
    pub line: usize,
    /// In bytes, from 0.
    pub column: usize,
    /// Code that adds to a type from somewhere else, such as an `impl` in Rust.
    pub is_addition: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub name: String,
    pub line: usize,
    /// In bytes, from 0.
    pub column: usize,
}

/// A type that extends or implements another one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inheritance {
    pub child: String,
    /// Without package or type arguments, like the type of a variable.
    pub parent: String,
}

/// A field, parameter or local variable with a known type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    /// Without package or type arguments: `List` for `java.util.List<Email>`.
    pub type_name: String,
    /// The type it is declared in. Null outside any type.
    pub owner: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Method {
    pub name: String,
    /// The type it is declared in. Null outside any type.
    pub owner: Option<String>,
    /// The line with the name, which annotations can push below `first_line`.
    pub line: usize,
    /// Where the name starts, in bytes from 0.
    pub column: usize,
    pub first_line: usize,
    pub last_line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub name: String,
    pub receiver: Receiver,
    pub line: usize,
    /// In bytes, from 0.
    pub column: usize,
    /// Index in `Symbols::methods`. Null for a call outside any method.
    pub caller: Option<usize>,
}

/// What a method is called on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Receiver {
    /// The object itself, as in `save()` or `this.save()`.
    OwnObject,
    /// A plain name, such as `viewers` or `this.viewers`.
    Named(String),
    /// A new object, as in `new Viewer()`. The call has the name of its type.
    NewObject,
    /// Something longer, such as the result of another call.
    Expression,
}

/// Code with mistakes in it gives whatever could still be read.
pub fn read_symbols(language: &Language, source: &str) -> Symbols {
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar)
        .expect("the grammar fits this tree-sitter version");
    let tree = parser
        .parse(source, None)
        .expect("parsing without a time limit always finishes");

    let mut found = FoundSymbols::default();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&language.query, tree.root_node(), source.as_bytes());
    while let Some(query_match) = matches.next() {
        found.add(&Captured {
            language,
            source,
            captures: query_match.captures(),
        });
    }
    found.finish()
}

/// One place a query found, with a node for each name.
struct Captured<'a, 'tree> {
    language: &'a Language,
    source: &'a str,
    captures: &'a [QueryCapture<'tree>],
}

impl<'a, 'tree> Captured<'a, 'tree> {
    fn node(&self, name: &str) -> Option<Node<'tree>> {
        let names = self.language.query.capture_names();
        self.captures
            .iter()
            .find(|capture| names[capture.index as usize] == name)
            .map(|capture| capture.node)
    }

    fn text(&self, node: Node) -> &'a str {
        &self.source[node.byte_range()]
    }

    fn type_name(&self, node: Node) -> String {
        simple_type_name(self.text(node), &self.language.empty_types).to_owned()
    }

    fn receiver(&self) -> Receiver {
        if self.node("call.new").is_some() {
            return Receiver::NewObject;
        }
        self.node("call.receiver")
            .map_or(Receiver::OwnObject, |receiver| {
                read_receiver(self.language, self.text(receiver))
            })
    }
}

/// What was found so far, with where it is in the file, in bytes.
#[derive(Default)]
struct FoundSymbols {
    types: Vec<(Range<usize>, Type)>,
    inheritances: Vec<Inheritance>,
    constants: Vec<String>,
    variables: Vec<(Range<usize>, Variable)>,
    methods: Vec<(Range<usize>, Method)>,
    calls: Vec<(Range<usize>, Call)>,
    mentions: Vec<Mention>,
}

impl FoundSymbols {
    fn add(&mut self, found: &Captured) {
        if let (Some(node), Some(name)) = (found.node("type"), found.node("type.name")) {
            let declared = Type {
                name: found.text(name).to_owned(),
                line: line_of(name),
                column: name.start_position().column,
                is_addition: found.node("type.addition").is_some(),
            };
            self.types.push((node.byte_range(), declared));
        }
        if let Some(name) = found.node("mention") {
            self.mentions.push(Mention {
                name: found.text(name).to_owned(),
                line: line_of(name),
                column: name.start_position().column,
            });
        }
        if let Some(name) = found.node("constant.name") {
            self.constants.push(found.text(name).to_owned());
        }
        if let (Some(child), Some(parent)) = (found.node("child.name"), found.node("child.parent"))
        {
            self.inheritances.push(Inheritance {
                child: found.text(child).to_owned(),
                parent: found.type_name(parent),
            });
        }
        if let (Some(name), Some(type_node)) =
            (found.node("variable.name"), found.node("variable.type"))
        {
            let variable = Variable {
                name: found.text(name).to_owned(),
                type_name: found.type_name(type_node),
                owner: None,
                line: line_of(name),
            };
            self.variables.push((name.byte_range(), variable));
        }
        if let (Some(node), Some(name)) = (found.node("method"), found.node("method.name")) {
            let method = Method {
                name: found.text(name).to_owned(),
                owner: None,
                line: line_of(name),
                column: name.start_position().column,
                first_line: line_of(node),
                last_line: node.end_position().row + 1,
            };
            self.methods.push((node.byte_range(), method));
        }
        if let Some(name) = found.node("call.name") {
            let call = Call {
                name: found.text(name).to_owned(),
                receiver: found.receiver(),
                line: line_of(name),
                column: name.start_position().column,
                caller: None,
            };
            self.calls.push((name.byte_range(), call));
        }
    }

    /// Puts everything in the order of the file, and looks up what each one is in.
    fn finish(mut self) -> Symbols {
        self.types.sort_by_key(|(range, _)| range.start);
        self.variables.sort_by_key(|(range, _)| range.start);
        self.methods.sort_by_key(|(range, _)| range.start);
        self.calls.sort_by_key(|(range, _)| range.start);
        let type_around = |position| {
            innermost_around(&self.types, position)
                .map(|index: usize| self.types[index].1.name.clone())
        };
        for (range, variable) in &mut self.variables {
            variable.owner = type_around(range.start);
        }
        for (range, method) in &mut self.methods {
            method.owner = type_around(range.start);
        }
        for (range, call) in &mut self.calls {
            call.caller = innermost_around(&self.methods, range.start);
        }
        Symbols {
            types: without_ranges(self.types),
            inheritances: self.inheritances,
            constants: self.constants,
            variables: without_ranges(self.variables),
            methods: without_ranges(self.methods),
            calls: without_ranges(self.calls),
            mentions: self.mentions,
        }
    }
}

fn line_of(node: Node) -> usize {
    node.start_position().row + 1
}

fn without_ranges<T>(entries: Vec<(Range<usize>, T)>) -> Vec<T> {
    entries.into_iter().map(|(_, entry)| entry).collect()
}

fn innermost_around<T>(ranges: &[(Range<usize>, T)], position: usize) -> Option<usize> {
    ranges
        .iter()
        .enumerate()
        .filter(|(_, (range, _))| range.contains(&position))
        .max_by_key(|(_, (range, _))| range.start)
        .map(|(index, _)| index)
}

/// `&mut java.util.List<Email>` becomes `List`, and `User | null` becomes `User` when `null` is an empty type.
fn simple_type_name<'a>(text: &'a str, empty_types: &[String]) -> &'a str {
    let without_arguments = text.split(['<', '[', '?']).next().unwrap_or(text);
    without_arguments
        .rsplit(|character: char| !is_name_character(character))
        .find(|part| !part.is_empty() && !empty_types.iter().any(|empty| empty == part))
        .unwrap_or(text)
}

fn read_receiver(language: &Language, text: &str) -> Receiver {
    if language.own_object_words.iter().any(|word| word == text) {
        return Receiver::OwnObject;
    }

    let is_plain_name = text.starts_with(is_name_character)
        && text
            .chars()
            .all(|character| is_name_character(character) || ".:".contains(character));
    if is_plain_name {
        Receiver::Named(text.to_owned())
    } else {
        Receiver::Expression
    }
}

fn is_name_character(character: char) -> bool {
    character.is_alphanumeric() || "_$".contains(character)
}
