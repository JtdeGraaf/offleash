use std::ops::Range;

use streaming_iterator::StreamingIterator as _;
use tree_sitter::{Node, Parser, QueryCursor};

use crate::language::Language;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Method {
    pub name: String,
    /// Null for a function outside any type.
    pub type_name: Option<String>,
    pub first_line: usize,
    pub last_line: usize,
}

/// What a method is called on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Receiver {
    /// Nothing is written, as in `save()`.
    Nothing,
    /// A plain name, such as `viewers` or `this.viewers`.
    Named(String),
    /// Something longer, such as the result of another call.
    Expression,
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

/// The methods a file has and the calls it makes. Lines count from 1.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Symbols {
    pub methods: Vec<Method>,
    pub calls: Vec<Call>,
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
    let mut types: Vec<(Range<usize>, &str)> = Vec::new();
    let mut methods: Vec<(Range<usize>, Method)> = Vec::new();
    let mut calls: Vec<(usize, Call)> = Vec::new();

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
            types.push((node.byte_range(), &source[name.byte_range()]));
        }
        if let (Some(node), Some(name)) = (node_named("method"), node_named("method.name")) {
            let method = Method {
                name: source[name.byte_range()].to_owned(),
                type_name: None,
                first_line: node.start_position().row + 1,
                last_line: node.end_position().row + 1,
            };
            methods.push((node.byte_range(), method));
        }
        if let Some(name) = node_named("call.name") {
            let call = Call {
                name: source[name.byte_range()].to_owned(),
                receiver: node_named("call.receiver").map_or(Receiver::Nothing, |node| {
                    read_receiver(&source[node.byte_range()])
                }),
                line: name.start_position().row + 1,
                column: name.start_position().column,
                caller: None,
            };
            calls.push((name.start_byte(), call));
        }
    }

    methods.sort_by_key(|(range, _)| range.start);
    calls.sort_by_key(|(start, _)| *start);
    for (range, method) in &mut methods {
        method.type_name =
            innermost_around(&types, range.start).map(|index| types[index].1.to_owned());
    }
    for (start, call) in &mut calls {
        call.caller = innermost_around(&methods, *start);
    }

    Symbols {
        methods: methods.into_iter().map(|(_, method)| method).collect(),
        calls: calls.into_iter().map(|(_, call)| call).collect(),
    }
}

fn innermost_around<T>(ranges: &[(Range<usize>, T)], position: usize) -> Option<usize> {
    ranges
        .iter()
        .enumerate()
        .filter(|(_, (range, _))| range.contains(&position))
        .max_by_key(|(_, (range, _))| range.start)
        .map(|(index, _)| index)
}

fn read_receiver(text: &str) -> Receiver {
    let is_plain_name = text
        .starts_with(|first: char| first.is_alphabetic() || "_$".contains(first))
        && text
            .chars()
            .all(|character| character.is_alphanumeric() || "_.:$".contains(character));
    if is_plain_name {
        Receiver::Named(text.to_owned())
    } else {
        Receiver::Expression
    }
}
