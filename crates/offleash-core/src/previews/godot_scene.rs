//! Reads the scenes of the Godot game engine, which are text.

use std::collections::HashMap;

use crate::previews::tree::{Part, Tree};

/// The path of the first node, which has all others in it.
const ROOT: &str = ".";
/// Attributes that say what and where a node is, or that only the engine needs. The others count as properties.
const OWN_ATTRIBUTES: [&str; 7] = [
    "name",
    "type",
    "parent",
    "instance",
    "unique_id",
    "index",
    "node_paths",
];

/// Starts with a line such as `[node name="Title" type="Label"]`.
struct Section<'a> {
    kind: &'a str,
    line: usize,
    attributes: Vec<(&'a str, &'a str)>,
    properties: Vec<(&'a str, &'a str)>,
}

/// What nodes refer to, by id.
struct Resources<'a> {
    /// The paths of other files.
    files: HashMap<&'a str, &'a str>,
    /// Those inside this file.
    inside: HashMap<&'a str, &'a Section<'a>>,
}

#[derive(Default)]
struct Nodes {
    tree: Tree,
    numbers_by_path: HashMap<String, usize>,
}

/// Null for a file that is not a scene.
pub fn read(_: &str, content: Vec<u8>) -> Option<Tree> {
    // Git can give the lines of a file on disk another ending.
    let text = String::from_utf8(content).ok()?.replace("\r\n", "\n");
    let sections = read_sections(&text);
    if sections.first()?.kind != "gd_scene" {
        return None;
    }
    let resources = Resources::new(&sections);
    let mut nodes = Nodes::default();
    for section in &sections {
        match section.kind {
            "node" => nodes.add(section, &resources),
            "connection" => nodes.connect(section),
            _ => {}
        }
    }
    Some(nodes.tree)
}

impl Nodes {
    fn add(&mut self, section: &Section, resources: &Resources) {
        let name = section.text("name").unwrap_or_default();
        let (path, parent) = match section.text("parent") {
            None => (ROOT.to_owned(), None),
            Some(ROOT) => (name.to_owned(), Some(ROOT)),
            Some(parent) => (format!("{parent}/{name}"), Some(parent)),
        };
        let kind = match (section.text("type"), section.find("instance")) {
            (Some(kind), _) => kind.to_owned(),
            (None, Some(scene)) => resources.name_in(scene),
            // It changes a node of the scene this one is made from.
            (None, None) => String::new(),
        };
        let own = section.attributes.iter();
        let own = own.filter(|(name, _)| !OWN_ATTRIBUTES.contains(name));
        let mut properties = Vec::new();
        for (name, value) in own.chain(&section.properties) {
            resources.describe(name, value, &mut Vec::new(), &mut properties);
        }
        let parent = parent.map(|parent| self.find_or_add(parent, section.line));
        self.push(
            path,
            Part {
                name: name.to_owned(),
                kind,
                id: section.find("unique_id").map(str::to_owned),
                parent,
                line: section.line,
                properties,
                is_elsewhere: false,
            },
        );
    }

    /// A signal counts as a property of the node that sends it.
    fn connect(&mut self, section: &Section) {
        let find = |name| section.text(name).unwrap_or_default();
        let from = self.find_or_add(find("from"), section.line);
        let method = match find("to") {
            ROOT => format!("{}()", find("method")),
            to => format!("{to}.{}()", find("method")),
        };
        let name = format!("signal {}", find("signal"));
        let properties = &mut self.tree.0[from].properties;
        match properties.iter_mut().find(|(known, _)| *known == name) {
            Some((_, methods)) => *methods = format!("{methods}, {method}"),
            None => properties.push((name, method)),
        }
    }

    /// A node of another scene that this one is made from is not in the file, so it gets its path as its name.
    fn find_or_add(&mut self, path: &str, line: usize) -> usize {
        if let Some(number) = self.numbers_by_path.get(path) {
            return *number;
        }
        let part = Part {
            name: path.to_owned(),
            kind: String::new(),
            id: None,
            parent: self.numbers_by_path.get(ROOT).copied(),
            line,
            properties: Vec::new(),
            is_elsewhere: true,
        };
        self.push(path.to_owned(), part)
    }

    fn push(&mut self, path: String, part: Part) -> usize {
        let number = self.tree.0.len();
        self.tree.0.push(part);
        self.numbers_by_path.insert(path, number);
        number
    }
}

impl<'a> Resources<'a> {
    fn new(sections: &'a [Section<'a>]) -> Self {
        let of_kind = |kind| {
            let sections = sections
                .iter()
                .filter(move |section: &&Section| section.kind == kind);
            sections.filter_map(|section| Some((section.text("id")?, section)))
        };
        let files = of_kind("ext_resource").filter_map(|(id, section)| {
            let path = section.text("path")?;
            Some((id, path.trim_start_matches("res://")))
        });
        Self {
            files: files.collect(),
            inside: of_kind("sub_resource").collect(),
        }
    }

    /// Adds the property, and those of the resources it uses. The engine gives resources another id at will, so ids
    /// are left out. The lines are of the resources it is in.
    fn describe(
        &self,
        name: &str,
        value: &str,
        lines_around: &mut Vec<usize>,
        properties: &mut Vec<(String, String)>,
    ) {
        properties.push((name.to_owned(), self.name_in(value)));
        let used: Vec<&str> = find_ids(value, "SubResource(\"").collect();
        for (number, id) in used.iter().enumerate() {
            let Some(resource) = self.inside.get(id) else {
                continue;
            };
            // A broken file can have resources that use each other.
            if lines_around.contains(&resource.line) {
                continue;
            }
            let name = match used.len() {
                1 => name.to_owned(),
                _ => format!("{name}[{number}]"),
            };
            lines_around.push(resource.line);
            for (inside, value) in &resource.properties {
                self.describe(&format!("{name}.{inside}"), value, lines_around, properties);
            }
            lines_around.pop();
        }
    }

    /// The value with names instead of ids.
    fn name_in(&self, value: &str) -> String {
        let mut named = value.to_owned();
        for id in find_ids(value, "ExtResource(\"") {
            let path = self.files.get(id).copied().unwrap_or(id);
            named = named.replace(&format!("ExtResource(\"{id}\")"), path);
        }
        for id in find_ids(value, "SubResource(\"") {
            let resource = self.inside.get(id);
            let kind = resource.and_then(|resource| resource.text("type"));
            let kind = kind.unwrap_or(id);
            named = named.replace(&format!("SubResource(\"{id}\")"), kind);
        }
        named
    }
}

fn find_ids<'a>(value: &'a str, start: &'a str) -> impl Iterator<Item = &'a str> {
    let uses = value.split(start).skip(1);
    uses.filter_map(|rest| Some(rest.split_once("\")")?.0))
}

impl<'a> Section<'a> {
    fn find(&self, name: &str) -> Option<&'a str> {
        let mut attributes = self.attributes.iter();
        attributes
            .find(|(known, _)| *known == name)
            .map(|(_, value)| *value)
    }

    /// Without the quotes around it.
    fn text(&self, name: &str) -> Option<&'a str> {
        self.find(name).map(|value| value.trim_matches('"'))
    }
}

/// Lines that are no part of a scene, such as those of a merge conflict, are skipped.
fn read_sections(text: &str) -> Vec<Section<'_>> {
    let mut sections: Vec<Section> = Vec::new();
    let mut rest = text;
    let mut line = 1;
    while !rest.is_empty() {
        let start = rest;
        if let Some(header) = rest.strip_prefix('[') {
            let (kind, attributes, after) = read_header(header);
            rest = after;
            sections.push(Section {
                kind,
                line,
                attributes,
                properties: Vec::new(),
            });
        } else {
            let end = rest.find('\n').unwrap_or(rest.len());
            let property = rest[..end].split_once(" = ");
            if let (Some((name, _)), Some(section)) = (property, sections.last_mut()) {
                let value;
                (value, rest) = split_value(&rest[name.len() + " = ".len()..], &['\n']);
                section.properties.push((name, value.trim_end()));
            } else {
                rest = &rest[end..];
            }
        }
        rest = rest.strip_prefix('\n').unwrap_or(rest);
        line += start[..start.len() - rest.len()].matches('\n').count();
    }
    sections
}

/// The kind of section, its attributes and the text after it.
fn read_header(header: &str) -> (&str, Vec<(&str, &str)>, &str) {
    let (kind, mut rest) = split_value(header, &[' ', ']']);
    let mut attributes = Vec::new();
    while let Some(attribute) = rest.strip_prefix(' ') {
        let Some((name, value)) = attribute.split_once('=') else {
            break;
        };
        let value_and_rest = split_value(value, &[' ', ']']);
        attributes.push((name, value_and_rest.0));
        rest = value_and_rest.1;
    }
    let end = rest.find('\n').unwrap_or(rest.len());
    (kind, attributes, &rest[end..])
}

/// Up to one of the ends that is not in a string or between brackets.
fn split_value<'a>(text: &'a str, ends: &[char]) -> (&'a str, &'a str) {
    let mut depth = 0_usize;
    let mut is_in_string = false;
    let mut is_escaped = false;
    for (position, character) in text.char_indices() {
        if is_in_string {
            is_in_string = is_escaped || character != '"';
            is_escaped = !is_escaped && character == '\\';
            continue;
        }
        if depth == 0 && ends.contains(&character) {
            return text.split_at(position);
        }
        match character {
            '"' => is_in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    (text, "")
}
