//! Compares two versions of a file that is made of parts in parts, such as a scene.

use std::collections::HashMap;

use crate::comments::Side;

/// A part always comes after the one it is in. The first one has all others in it.
#[derive(Debug, Default)]
pub struct Tree(pub Vec<Part>);

#[derive(Debug)]
pub struct Part {
    pub name: String,
    /// Such as its type. Empty when the file doesn't say.
    pub kind: String,
    /// Stays the same when the part gets another name or place. Null when the file has none.
    pub id: Option<String>,
    /// The number of the part it is in.
    pub parent: Option<usize>,
    pub line: usize,
    pub properties: Vec<(String, String)>,
    /// The part itself is in another file, so only what is in it can be told.
    pub is_elsewhere: bool,
}

/// What a reader sees of one part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartChange {
    pub depth: usize,
    pub name: String,
    pub kind: String,
    pub fate: PartFate,
    /// In the old code for one that is gone, otherwise in the new code.
    pub line: usize,
    /// Empty for a part that is new or gone.
    pub properties: Vec<PropertyChange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartFate {
    /// It is only here for what changed inside it.
    Same,
    New,
    Changed,
    /// With the names of the parts it was in.
    Moved(String),
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyChange {
    pub name: String,
    /// Null when it was not there.
    pub before: Option<String>,
    pub now: Option<String>,
}

impl PartChange {
    pub fn side(&self) -> Side {
        match self.fate {
            PartFate::Gone => Side::Old,
            _ => Side::New,
        }
    }
}

/// The parts that changed, and the ones around them. Of a part that is gone, what was in it is left out.
pub fn compare(before: &Tree, now: &Tree) -> Vec<PartChange> {
    let comparison = Comparison::new(before, now);
    let mut changes = Vec::new();
    for root in now.parts_in(None) {
        comparison.tell(root, 0, &mut changes);
    }
    comparison.tell_gone(None, 0, &mut changes);
    changes
}

struct Comparison<'a> {
    before: &'a Tree,
    now: &'a Tree,
    /// For each part of now the one it was before. Null for a new one.
    pairs: Vec<Option<usize>>,
    /// The parts of before that are gone.
    is_gone: Vec<bool>,
}

impl<'a> Comparison<'a> {
    fn new(before: &'a Tree, now: &'a Tree) -> Self {
        let mut comparison = Self {
            before,
            now,
            pairs: vec![None; now.0.len()],
            is_gone: vec![true; before.0.len()],
        };
        comparison.pair_all(Self::find_by_id);
        comparison.pair_all(Self::find_in_place);
        // After a part that moved, what is in it can be found in place.
        comparison.pair_all(|this, number| {
            let in_place = this.find_in_place(number);
            in_place
                .or_else(|| this.find_moved(number))
                .or_else(|| this.find_renamed(number))
        });
        comparison
    }

    fn pair_all(&mut self, find: impl Fn(&Self, usize) -> Option<usize>) {
        for number in 0..self.now.0.len() {
            if self.pairs[number].is_some() {
                continue;
            }
            if let Some(old) = find(self, number) {
                self.pairs[number] = Some(old);
                self.is_gone[old] = false;
            }
        }
    }

    fn find_by_id(&self, number: usize) -> Option<usize> {
        let id = self.now.0[number].id.as_ref()?;
        self.find_only(|old| old.id.as_ref() == Some(id))
    }

    fn find_in_place(&self, number: usize) -> Option<usize> {
        let part = &self.now.0[number];
        let Some(parent) = part.parent else {
            return self.find_only(|old| old.parent.is_none());
        };
        let parent = self.pairs[parent]?;
        self.find_only(|old| old.parent == Some(parent) && old.name == part.name)
    }

    fn find_moved(&self, number: usize) -> Option<usize> {
        let part = &self.now.0[number];
        self.find_only(|old| old.name == part.name && old.kind == part.kind)
    }

    /// Only when nothing else about it changed, or it could just as well be another one.
    fn find_renamed(&self, number: usize) -> Option<usize> {
        let part = &self.now.0[number];
        let parent = self.pairs[part.parent?]?;
        self.find_only(|old| {
            let is_same = old.kind == part.kind && old.properties == part.properties;
            let is_known = !old.is_elsewhere && !part.is_elsewhere;
            old.parent == Some(parent) && is_same && is_known
        })
    }

    /// Null when several of the parts that are left fit, because then it would be a guess.
    fn find_only(&self, fits: impl Fn(&Part) -> bool) -> Option<usize> {
        let left = self.before.0.iter().enumerate();
        let mut found = left.filter(|(number, old)| self.is_gone[*number] && fits(old));
        let (number, _) = found.next()?;
        found.next().is_none().then_some(number)
    }

    fn tell(&self, number: usize, depth: usize, changes: &mut Vec<PartChange>) {
        let part = &self.now.0[number];
        let old = self.pairs[number];
        let properties = old.map_or_else(Vec::new, |old| {
            compare_properties(&self.before.0[old], part)
        });
        let fate = match old {
            _ if part.is_elsewhere => PartFate::Same,
            None => PartFate::New,
            Some(old) if self.is_moved(part, old) => PartFate::Moved(self.before.path_to(old)),
            Some(_) if properties.is_empty() => PartFate::Same,
            Some(_) => PartFate::Changed,
        };
        let is_same = fate == PartFate::Same;
        let place = changes.len();
        changes.push(PartChange::new(part, depth, fate, properties));
        for inside in self.now.parts_in(Some(number)) {
            self.tell(inside, depth + 1, changes);
        }
        if old.is_some() {
            self.tell_gone(old, depth + 1, changes);
        }
        if is_same && changes.len() == place + 1 {
            changes.pop();
        }
    }

    fn tell_gone(&self, parent: Option<usize>, depth: usize, changes: &mut Vec<PartChange>) {
        let gone = self.before.parts_in(parent);
        let gone = gone.filter(|number| self.is_gone[*number]);
        for number in gone {
            let part = &self.before.0[number];
            if part.is_elsewhere {
                self.tell_gone(Some(number), depth, changes);
            } else {
                changes.push(PartChange::new(part, depth, PartFate::Gone, Vec::new()));
            }
        }
    }

    fn is_moved(&self, part: &Part, old: usize) -> bool {
        let parent = part.parent.map(|parent| self.pairs[parent]);
        parent != self.before.0[old].parent.map(Some)
    }
}

impl Tree {
    fn parts_in(&self, parent: Option<usize>) -> impl Iterator<Item = usize> {
        let parts = self.0.iter().enumerate();
        parts
            .filter(move |(_, part)| part.parent == parent)
            .map(|(number, _)| number)
    }

    /// The names of the parts this one is in.
    fn path_to(&self, number: usize) -> String {
        let mut names = Vec::new();
        let mut next = self.0[number].parent;
        while let Some(parent) = next {
            names.push(self.0[parent].name.as_str());
            next = self.0[parent].parent;
        }
        names.reverse();
        names.join("/")
    }
}

impl PartChange {
    fn new(part: &Part, depth: usize, fate: PartFate, properties: Vec<PropertyChange>) -> Self {
        Self {
            depth,
            name: part.name.clone(),
            kind: part.kind.clone(),
            fate,
            line: part.line,
            properties,
        }
    }
}

fn compare_properties(old: &Part, new: &Part) -> Vec<PropertyChange> {
    let own = [
        ("name", &old.name, &new.name),
        ("type", &old.kind, &new.kind),
    ];
    let own = own.map(|(name, before, now)| (name, Some(before), Some(now)));
    let before: HashMap<&String, &String> = old.properties.iter().map(|(a, b)| (a, b)).collect();
    let now: HashMap<&String, &String> = new.properties.iter().map(|(a, b)| (a, b)).collect();
    let here = new.properties.iter();
    let here = here.map(|(name, value)| (name.as_str(), before.get(name).copied(), Some(value)));
    let gone = old.properties.iter();
    let gone = gone.filter(|(name, _)| !now.contains_key(name));
    let gone = gone.map(|(name, value)| (name.as_str(), Some(value), None));
    own.into_iter()
        .chain(here)
        .chain(gone)
        .filter(|(_, before, now)| before != now)
        .map(|(name, before, now)| PropertyChange {
            name: name.to_owned(),
            before: before.cloned(),
            now: now.cloned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each line is a part, with two spaces for every part it is in, such as `Label Title text=Hi`.
    fn tree(text: &str) -> Tree {
        let mut tree = Tree::default();
        let mut around: Vec<usize> = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let depth = (line.len() - line.trim_start().len()) / 2;
            around.truncate(depth);
            let mut words = line.split_whitespace();
            let (kind, name) = (words.next().unwrap(), words.next().unwrap());
            let mut properties: Vec<(String, String)> = words
                .map(|word| word.split_once('=').unwrap())
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect();
            let id = properties.iter().position(|(name, _)| name == "id");
            tree.0.push(Part {
                name: name.to_owned(),
                kind: kind.to_owned(),
                id: id.map(|position| properties.remove(position).1),
                parent: around.last().copied(),
                line: number + 1,
                properties,
                is_elsewhere: kind == "elsewhere",
            });
            around.push(number);
        }
        tree
    }

    fn tell(before: &str, now: &str) -> Vec<String> {
        let changes = compare(&tree(before), &tree(now));
        let tell = |change: PartChange| {
            let properties = change.properties.iter().map(|one| {
                let [before, now] = [&one.before, &one.now].map(|value| value.as_deref());
                let [before, now] = [before, now].map(|value| value.unwrap_or("none"));
                format!(" {}:{before}>{now}", one.name)
            });
            let properties: String = properties.collect();
            let space = "  ".repeat(change.depth);
            let (name, line) = (change.name, change.line);
            format!("{space}{name} {:?} {line}{properties}", change.fate)
        };
        changes.into_iter().map(tell).collect()
    }

    #[test]
    fn only_what_changed_is_told_with_the_parts_around_it() {
        let before = "Panel Root\n  Box Rows\n    Label Title text=Hi size=1\n    Label Old\n      Icon Star\n  Box Other\n    Label Same";
        let now = "Panel Root\n  Box Rows\n    Label Title text=Hello wide=yes\n    Button Close\n  Box Other\n    Label Same";

        assert_eq!(
            tell(before, now),
            [
                "Root Same 1",
                "  Rows Same 2",
                "    Title Changed 3 text:Hi>Hello wide:none>yes size:1>none",
                "    Close New 4",
                "    Old Gone 4",
            ]
        );
        assert_eq!(tell(before, before), [""; 0]);
    }

    #[test]
    fn a_part_that_moved_takes_along_what_is_in_it() {
        let before = "Panel Root\n  Box List\n    Label First\n    Label Second size=1";
        let now =
            "Panel Root\n  Scroll View\n    Box List\n      Label First\n      Label Second size=2";

        assert_eq!(
            tell(before, now),
            [
                "Root Same 1",
                "  View New 2",
                "    List Moved(\"Root\") 3",
                "      Second Changed 5 size:1>2",
            ]
        );
    }

    #[test]
    fn another_name_or_type_is_a_change() {
        let before = "Panel Root\n  Box Rows size=1\n    Label Title\n  Label Text";
        let now = "Panel Main\n  Box List size=1\n    Label Title\n  Button Text";

        assert_eq!(
            tell(before, now),
            [
                "Main Changed 1 name:Root>Main",
                "  List Changed 2 name:Rows>List",
                "  Text Changed 4 type:Label>Button",
            ]
        );
    }

    #[test]
    fn a_part_that_could_be_several_others_is_new() {
        let before = "Panel Root\n  Box One\n    Icon Star\n  Box Two\n    Icon Star";
        let now = "Panel Root\n  Icon Star";

        assert_eq!(
            tell(before, now),
            [
                "Root Same 1",
                "  Star New 2",
                "  One Gone 2",
                "  Two Gone 4"
            ]
        );
    }

    #[test]
    fn an_id_finds_a_part_with_another_name_in_another_place() {
        let before = "Panel Root\n  Box Rows\n    Label Title id=7 size=1";
        let now = "Panel Root\n  Box Rows\n  Label Heading id=7 size=2";

        assert_eq!(
            tell(before, now),
            [
                "Root Same 1",
                "  Heading Moved(\"Root/Rows\") 3 name:Title>Heading size:1>2",
            ]
        );
    }

    #[test]
    fn a_part_in_another_file_is_only_there_for_what_is_in_it() {
        let before = "Panel Root\n  elsewhere Bar\n    Label Title\n    Label Old";
        let now = "Panel Root\n  elsewhere Bar/Row\n    Label Title";

        assert_eq!(
            tell(before, now),
            [
                "Root Same 1",
                "  Bar/Row Same 2",
                "    Title Moved(\"Root/Bar\") 3",
                "  Old Gone 4",
            ]
        );
    }

    #[test]
    fn a_new_file_is_new_as_a_whole_and_a_deleted_one_is_gone() {
        assert_eq!(
            tell("", "Panel Root\n  Label Title"),
            ["Root New 1", "  Title New 2"]
        );
        assert_eq!(tell("Panel Root\n  Label Title", ""), ["Root Gone 1"]);
    }
}
