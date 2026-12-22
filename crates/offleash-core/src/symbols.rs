use std::ops::Range;

use streaming_iterator::StreamingIterator as _;
use tree_sitter::{Node, Parser, QueryCursor};

use crate::language::Language;

/// What a file declares and the calls it makes. Lines count from 1.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Symbols {
    pub types: Vec<Type>,
    pub inheritances: Vec<Inheritance>,
    pub variables: Vec<Variable>,
    pub methods: Vec<Method>,
    pub calls: Vec<Call>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Type {
    pub name: String,
    pub line: usize,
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
    /// It is in a part of the file that is only for tests.
    pub is_test: bool,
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

    let capture_names = language.query.capture_names();
    let text_of = |node: Node| &source[node.byte_range()];
    let line_of = |node: Node| node.start_position().row + 1;
    let mut types: Vec<(Range<usize>, Type)> = Vec::new();
    let mut test_areas: Vec<Range<usize>> = Vec::new();
    let mut inheritances: Vec<Inheritance> = Vec::new();
    let mut variables: Vec<(Range<usize>, Variable)> = Vec::new();
    let mut methods: Vec<(Range<usize>, Method)> = Vec::new();
    let mut calls: Vec<(Range<usize>, Call)> = Vec::new();

    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&language.query, tree.root_node(), source.as_bytes());
    while let Some(found) = matches.next() {
        let node_named = |name: &str| -> Option<Node> {
            found
                .captures()
                .iter()
                .find(|capture| capture_names[capture.index as usize] == name)
                .map(|capture| capture.node)
        };

        if let (Some(node), Some(name)) = (node_named("type"), node_named("type.name")) {
            let declared = Type {
                name: text_of(name).to_owned(),
                line: line_of(name),
            };
            types.push((node.byte_range(), declared));
        }
        if let Some(area) = node_named("test.area") {
            test_areas.push(area.byte_range());
        }
        if let (Some(child), Some(parent)) = (node_named("child.name"), node_named("child.parent"))
        {
            inheritances.push(Inheritance {
                child: text_of(child).to_owned(),
                parent: simple_type_name(text_of(parent)).to_owned(),
            });
        }
        if let (Some(name), Some(type_node)) =
            (node_named("variable.name"), node_named("variable.type"))
        {
            let variable = Variable {
                name: text_of(name).to_owned(),
                type_name: simple_type_name(text_of(type_node)).to_owned(),
                owner: None,
                line: line_of(name),
            };
            variables.push((name.byte_range(), variable));
        }
        if let (Some(node), Some(name)) = (node_named("method"), node_named("method.name")) {
            let method = Method {
                name: text_of(name).to_owned(),
                owner: None,
                line: line_of(name),
                column: name.start_position().column,
                first_line: line_of(node),
                last_line: node.end_position().row + 1,
                is_test: false,
            };
            methods.push((node.byte_range(), method));
        }
        if let Some(name) = node_named("call.name") {
            let receiver = if node_named("call.new").is_some() {
                Receiver::NewObject
            } else {
                node_named("call.receiver").map_or(Receiver::OwnObject, |receiver| {
                    read_receiver(language, text_of(receiver))
                })
            };
            let call = Call {
                name: text_of(name).to_owned(),
                receiver,
                line: line_of(name),
                column: name.start_position().column,
                caller: None,
            };
            calls.push((name.byte_range(), call));
        }
    }

    types.sort_by_key(|(range, _)| range.start);
    variables.sort_by_key(|(range, _)| range.start);
    methods.sort_by_key(|(range, _)| range.start);
    calls.sort_by_key(|(range, _)| range.start);
    let type_around = |position| {
        innermost_around(&types, position).map(|index: usize| types[index].1.name.clone())
    };
    for (range, variable) in &mut variables {
        variable.owner = type_around(range.start);
    }
    for (range, method) in &mut methods {
        method.owner = type_around(range.start);
        method.is_test = test_areas.iter().any(|area| area.contains(&range.start));
    }
    for (range, call) in &mut calls {
        call.caller = innermost_around(&methods, range.start);
    }

    Symbols {
        types: without_ranges(types),
        inheritances,
        variables: without_ranges(variables),
        methods: without_ranges(methods),
        calls: without_ranges(calls),
    }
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

/// `&mut java.util.List<Email>` becomes `List`.
fn simple_type_name(text: &str) -> &str {
    let without_arguments = text.split(['<', '[', '?']).next().unwrap_or(text);
    without_arguments
        .rsplit(|character: char| !is_name_character(character))
        .find(|part| !part.is_empty())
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
