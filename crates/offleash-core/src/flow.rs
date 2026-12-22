//! Puts changes in the order the code runs, worked out from the code itself.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::RangeInclusive;

use crate::changes::FileChange;
use crate::index::{Caller, Index, Place};
use crate::patch::Patch;
use crate::symbols::Call;

/// All changes as steps to read one after the other. Every changed line is in it exactly once.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Flow {
    pub steps: Vec<Step>,
    /// Changes without a place in the flow, such as documentation and settings.
    pub rest: Vec<FileChange>,
}

/// A changed method, with the helpers in its file that only it uses, and the tests that call it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The method's name, with its type in front when it has one.
    pub name: String,
    pub place: Place,
    /// How many steps above it lead here.
    pub depth: usize,
    /// The changed code: first the step's own file, then tests.
    pub parts: Vec<FileChange>,
    /// Calls that surely go to the method, in the whole repository without its tests.
    pub callers: usize,
    /// The ones in code that didn't change, which the change might break.
    pub callers_outside: usize,
    /// False when no test can be calling it directly.
    pub has_test: bool,
}

/// A method that changed.
struct Unit {
    path: String,
    name: String,
    owner: Option<String>,
    line: usize,
    lines: RangeInclusive<usize>,
    is_test: bool,
}

pub fn work_out_flow(index: &Index, changes: &[FileChange]) -> Flow {
    let patches: BTreeMap<&str, Patch> = changes
        .iter()
        .filter(|change| !change.is_generated)
        .map(|change| (change.path.as_str(), Patch::read(&change.patch)))
        .collect();
    let units = find_units(index, &patches);
    let calls = find_calls(index, &units);

    let order = order_units(&units, &calls);
    let mut plan = Plan::new(&order);
    plan.place_tests(index, &units, &calls, &patches);
    plan.place_what_is_left(&patches, &units);

    let steps = order
        .iter()
        .enumerate()
        .map(|(number, ordered)| {
            let unit = &units[ordered.units[0]];
            let parts = plan.parts_of(number, changes, &patches, &units);
            describe_step(index, unit, ordered.depth, parts, &units)
        })
        .collect();
    let rest = changes
        .iter()
        .filter_map(|change| {
            let Some(patch) = patches.get(change.path.as_str()) else {
                return Some(change.clone());
            };
            if patch.changed_lines().next().is_none() {
                return Some(change.clone());
            }
            let kept = patch.with_only(|line| {
                let unit = unit_at(&units, &change.path, line.new);
                plan.step_of(&change.path, unit).is_none()
            })?;
            Some(FileChange {
                patch: kept,
                ..change.clone()
            })
        })
        .collect();
    Flow { steps, rest }
}

/// The outermost methods around changed lines. Functions inside them belong to them.
fn find_units(index: &Index, patches: &BTreeMap<&str, Patch>) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    for (path, patch) in patches {
        let Some(symbols) = index.files().get(*path) else {
            continue;
        };
        let changed: BTreeSet<usize> = patch.changed_lines().map(|line| line.new).collect();
        let first_unit = units.len();
        // They are sorted by where they start, so an outer method comes before its inner ones.
        for method in &symbols.methods {
            let is_inside = units[first_unit..]
                .iter()
                .any(|outer| outer.lines.contains(&method.first_line));
            let lines = method.first_line..=method.last_line;
            if is_inside || changed.range(lines.clone()).next().is_none() {
                continue;
            }
            units.push(Unit {
                path: (*path).to_owned(),
                name: method.name.clone(),
                owner: method.owner.clone(),
                line: method.line,
                lines,
                is_test: method.is_test || index.is_test_file(path),
            });
        }
    }
    units
}

/// Which changed methods each changed method calls, in the order of the calls.
fn find_calls(index: &Index, units: &[Unit]) -> Vec<Vec<usize>> {
    units
        .iter()
        .enumerate()
        .map(|(number, unit)| {
            let mut called = Vec::new();
            for call in &index.files()[&unit.path].calls {
                if !unit.lines.contains(&call.line) {
                    continue;
                }
                for target in changed_targets(index, &unit.path, call, units) {
                    if target != number && !called.contains(&target) {
                        called.push(target);
                    }
                }
            }
            called
        })
        .collect()
}

/// The changed methods a call leads to. When the name alone can't decide between several, none.
fn changed_targets(index: &Index, path: &str, call: &Call, units: &[Unit]) -> Vec<usize> {
    let definitions = index.find_definitions(path, call);
    let direct: BTreeSet<usize> = definitions
        .iter()
        .filter_map(|place| unit_at(units, &place.path, place.line))
        .collect();
    if direct.len() > 1 {
        return Vec::new();
    }
    // A call to an interface continues in the classes that implement it.
    let overriding = definitions
        .iter()
        .filter(|_| definitions.len() == 1)
        .flat_map(|place| index.find_overrides(place));
    let implementations = overriding.filter_map(|place| unit_at(units, &place.path, place.line));
    let mut targets: Vec<usize> = direct.into_iter().collect();
    for target in implementations {
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    targets
}

fn callers_of(unit: usize, calls: &[Vec<usize>]) -> impl Iterator<Item = usize> {
    calls
        .iter()
        .enumerate()
        .filter(move |(_, called)| called.contains(&unit))
        .map(|(caller, _)| caller)
}

/// The methods of one step, its own method first.
struct OrderedStep {
    units: Vec<usize>,
    depth: usize,
}

/// Starts at methods no other changed method calls, and follows the calls down from there.
fn order_units(units: &[Unit], calls: &[Vec<usize>]) -> Vec<OrderedStep> {
    let code: Vec<usize> = (0..units.len())
        .filter(|&unit| !units[unit].is_test)
        .collect();
    let callers = |unit: usize| -> Vec<usize> {
        callers_of(unit, calls)
            .filter(|&caller| !units[caller].is_test)
            .collect()
    };
    let mut starts: Vec<usize> = code
        .iter()
        .copied()
        .filter(|&unit| callers(unit).is_empty())
        .collect();
    // The longest flow is most likely what the change is about.
    starts.sort_by_key(|&start| Reverse(count_reached(start, calls)));

    let mut walk = Walk {
        units,
        calls,
        seen: HashSet::new(),
        steps: Vec::new(),
    };
    // Methods that call each other in a circle have no start, so they come after.
    for start in starts.into_iter().chain(code.iter().copied()) {
        if walk.seen.insert(start) {
            walk.add_step(start, 0, &callers);
        }
    }
    walk.steps
}

struct Walk<'a> {
    units: &'a [Unit],
    calls: &'a [Vec<usize>],
    seen: HashSet<usize>,
    steps: Vec<OrderedStep>,
}

impl Walk<'_> {
    fn add_step(&mut self, start: usize, depth: usize, callers: &impl Fn(usize) -> Vec<usize>) {
        let mut members = vec![start];
        while let Some(helper) = self.find_helper(&members, callers) {
            self.seen.insert(helper);
            members.push(helper);
        }
        let next_steps: Vec<usize> = members
            .iter()
            .flat_map(|&member| &self.calls[member])
            .copied()
            .filter(|&called| !self.units[called].is_test)
            .collect();
        self.steps.push(OrderedStep {
            units: members,
            depth,
        });
        for next in next_steps {
            if self.seen.insert(next) {
                self.add_step(next, depth + 1, callers);
            }
        }
    }

    /// A method in the same file that only these methods call.
    fn find_helper(
        &self,
        members: &[usize],
        callers: &impl Fn(usize) -> Vec<usize>,
    ) -> Option<usize> {
        members
            .iter()
            .flat_map(|&member| &self.calls[member])
            .copied()
            .filter(|&called| !self.units[called].is_test && !self.seen.contains(&called))
            .filter(|&called| self.units[called].path == self.units[members[0]].path)
            .find(|&called| {
                callers(called)
                    .iter()
                    .all(|caller| members.contains(caller))
            })
    }
}

/// The code a test calls, also through other test code.
fn called_code(test: usize, units: &[Unit], calls: &[Vec<usize>]) -> BTreeSet<usize> {
    let mut code = BTreeSet::new();
    let mut seen = HashSet::from([test]);
    let mut waiting = vec![test];
    while let Some(unit) = waiting.pop() {
        for &called in &calls[unit] {
            if !units[called].is_test {
                code.insert(called);
            } else if seen.insert(called) {
                waiting.push(called);
            }
        }
    }
    code
}

fn count_reached(start: usize, calls: &[Vec<usize>]) -> usize {
    let mut seen = HashSet::from([start]);
    let mut waiting = vec![start];
    while let Some(unit) = waiting.pop() {
        for &called in &calls[unit] {
            if seen.insert(called) {
                waiting.push(called);
            }
        }
    }
    seen.len()
}

/// Which step every changed line goes to.
struct Plan {
    step_of_unit: HashMap<usize, usize>,
    /// For the lines of a file outside any changed method.
    step_of_file: HashMap<String, usize>,
}

impl Plan {
    fn new(order: &[OrderedStep]) -> Self {
        let step_of_unit = order
            .iter()
            .enumerate()
            .flat_map(|(number, step)| step.units.iter().map(move |&unit| (unit, number)))
            .collect();
        Self {
            step_of_unit,
            step_of_file: HashMap::new(),
        }
    }

    fn step_of(&self, path: &str, unit: Option<usize>) -> Option<usize> {
        match unit {
            Some(unit) => self.step_of_unit.get(&unit).copied(),
            None => self.step_of_file.get(path).copied(),
        }
    }

    /// A test goes with the first step it calls, and its helpers go with it.
    fn place_tests(
        &mut self,
        index: &Index,
        units: &[Unit],
        calls: &[Vec<usize>],
        patches: &BTreeMap<&str, Patch>,
    ) {
        let tests: Vec<usize> = (0..units.len())
            .filter(|&unit| units[unit].is_test)
            .collect();
        for &test in &tests {
            let step = called_code(test, units, calls)
                .iter()
                .filter_map(|called| self.step_of_unit.get(called))
                .min();
            if let Some(&step) = step {
                self.step_of_unit.insert(test, step);
            }
        }
        // What only tests use and calls no code itself, such as a function that makes test data.
        for &test in &tests {
            let caller_step = callers_of(test, calls)
                .filter_map(|caller| self.step_of_unit.get(&caller).copied())
                .min();
            if let (false, Some(step)) = (self.step_of_unit.contains_key(&test), caller_step) {
                self.step_of_unit.insert(test, step);
            }
        }

        // In some languages a test is no method but a call, so what the changed lines call decides.
        for (path, patch) in patches {
            let Some(symbols) = index
                .files()
                .get(*path)
                .filter(|_| index.is_test_file(path))
            else {
                continue;
            };
            let changed: BTreeSet<usize> = patch.changed_lines().map(|line| line.new).collect();
            let called = symbols
                .calls
                .iter()
                .filter(|call| changed.contains(&call.line))
                .flat_map(|call| changed_targets(index, path, call, units))
                .filter(|&target| !units[target].is_test)
                .filter_map(|target| self.step_of_unit.get(&target).copied())
                .min();
            if let Some(step) = called {
                self.step_of_file.insert((*path).to_owned(), step);
            }
        }
    }

    /// Imports, fields and the like are read with the first step in their file.
    fn place_what_is_left(&mut self, patches: &BTreeMap<&str, Patch>, units: &[Unit]) {
        for path in patches.keys() {
            if self.step_of_file.contains_key(*path) {
                continue;
            }
            let first_step = units
                .iter()
                .enumerate()
                .filter(|(_, unit)| unit.path == *path)
                .filter_map(|(number, _)| self.step_of_unit.get(&number).copied())
                .min();
            if let Some(step) = first_step {
                self.step_of_file.insert((*path).to_owned(), step);
            }
        }
        // Test code that calls nothing known stays with the rest of its file.
        for (number, unit) in units.iter().enumerate() {
            if let (true, Some(&step)) = (unit.is_test, self.step_of_file.get(&unit.path)) {
                self.step_of_unit.entry(number).or_insert(step);
            }
        }
    }

    fn parts_of(
        &self,
        step: usize,
        changes: &[FileChange],
        patches: &BTreeMap<&str, Patch>,
        units: &[Unit],
    ) -> Vec<FileChange> {
        changes
            .iter()
            .filter_map(|change| {
                let patch = patches.get(change.path.as_str())?;
                let kept = patch.with_only(|line| {
                    let unit = unit_at(units, &change.path, line.new);
                    self.step_of(&change.path, unit) == Some(step)
                })?;
                Some(FileChange {
                    patch: kept,
                    ..change.clone()
                })
            })
            .collect()
    }
}

fn describe_step(
    index: &Index,
    unit: &Unit,
    depth: usize,
    mut parts: Vec<FileChange>,
    units: &[Unit],
) -> Step {
    parts.sort_by_key(|part| (part.path != unit.path, index.is_test_file(&part.path)));
    let method = index.files()[&unit.path]
        .methods
        .iter()
        .find(|method| method.line == unit.line && method.name == unit.name);
    let callers = method.map_or(Vec::new(), |method| {
        index.find_possible_callers(&unit.path, method)
    });
    let (in_tests, in_code): (Vec<&Caller>, Vec<&Caller>) = callers
        .iter()
        .filter(|caller| {
            !(caller.place.path == unit.path && unit.lines.contains(&caller.place.line))
        })
        .partition(|caller| index.is_in_test(&caller.place));
    // A wrong warning is worse than none, so a guess counts as a test but not as a caller.
    let sure_callers: Vec<&&Caller> = in_code.iter().filter(|caller| !caller.is_guess).collect();
    let callers_outside = sure_callers
        .iter()
        .filter(|caller| unit_at(units, &caller.place.path, caller.place.line).is_none())
        .count();
    Step {
        name: match &unit.owner {
            Some(owner) if *owner != unit.name => format!("{owner}.{}", unit.name),
            _ => unit.name.clone(),
        },
        place: Place {
            path: unit.path.clone(),
            line: unit.line,
        },
        depth,
        parts,
        callers: sure_callers.len(),
        callers_outside,
        has_test: !in_tests.is_empty(),
    }
}

fn unit_at(units: &[Unit], path: &str, line: usize) -> Option<usize> {
    // They are sorted by path.
    let first = units.partition_point(|unit| unit.path.as_str() < path);
    units[first..]
        .iter()
        .take_while(|unit| unit.path == path)
        .position(|unit| unit.lines.contains(&line))
        .map(|position| first + position)
}
