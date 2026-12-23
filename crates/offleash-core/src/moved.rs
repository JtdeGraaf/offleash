//! Finds code that was only moved: removed in one place and added in another, also in another file.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::changes::FileChange;
use crate::patch::{LineKind, Patch, PatchLine};
use crate::settings::MovedCodeSettings;

/// One stretch of code that moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedCode {
    pub from_path: String,
    pub to_path: String,
    /// In order, and never empty. Lines between two pieces changed during the move.
    pub pieces: Vec<MovedPiece>,
}

/// Lines that are the same in both places, apart from their indentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MovedPiece {
    pub old_line: usize,
    pub new_line: usize,
    pub count: usize,
}

struct Line<'a> {
    file: usize,
    /// Changed lines that touch each other have the same number.
    block: usize,
    number: usize,
    /// Without indentation.
    code: &'a str,
    letters: usize,
}

/// The same lines on both sides, as positions in the lists of removed and added lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    old: usize,
    new: usize,
    count: usize,
}

struct ChangedLines<'a> {
    removed: Vec<Line<'a>>,
    added: Vec<Line<'a>>,
}

/// The lines that already belong to a run. Every line moves only once.
struct Taken {
    removed: Vec<bool>,
    added: Vec<bool>,
}

/// Generated files are left out, because nobody reads them.
pub fn find_moved_code(changes: &[FileChange], settings: &MovedCodeSettings) -> Vec<MovedCode> {
    let lines = ChangedLines::read(changes);
    let runs = choose_runs(&lines, settings);
    join_runs(&lines, runs, settings.lines_between)
        .into_iter()
        // Code that stayed where it is, and only got another indentation.
        .filter(|joined| lines.removed[joined[0].old].block != lines.added[joined[0].new].block)
        .map(|joined| MovedCode {
            from_path: changes[lines.removed[joined[0].old].file].path.clone(),
            to_path: changes[lines.added[joined[0].new].file].path.clone(),
            pieces: joined
                .iter()
                .map(|run| MovedPiece {
                    old_line: lines.removed[run.old].number,
                    new_line: lines.added[run.new].number,
                    count: run.count,
                })
                .collect(),
        })
        .collect()
}

impl<'a> ChangedLines<'a> {
    fn read(changes: &'a [FileChange]) -> Self {
        let mut lines = Self {
            removed: Vec::new(),
            added: Vec::new(),
        };
        let mut block_number = 0;
        for (file, change) in changes.iter().enumerate() {
            if change.is_generated {
                continue;
            }
            for block in Patch::read(&change.patch).blocks() {
                block_number += 1;
                for line in block {
                    lines.add(file, block_number, line);
                }
            }
        }
        lines
    }

    fn add(&mut self, file: usize, block: usize, line: &PatchLine<'a>) {
        let (side, number) = match line.kind {
            LineKind::Removed => (&mut self.removed, line.old),
            LineKind::Added => (&mut self.added, line.new),
            LineKind::Same => return,
        };
        let code = line.code().trim();
        side.push(Line {
            file,
            block,
            number,
            code,
            letters: code.chars().filter(|one| one.is_alphanumeric()).count(),
        });
    }

    fn is_same(&self, old: usize, new: usize) -> bool {
        self.removed[old].code == self.added[new].code
    }

    /// Every longest run of the same lines. A line can be in several.
    fn find_runs(&self, most_places: usize) -> Vec<Run> {
        let mut places: HashMap<&str, Vec<usize>> = HashMap::new();
        for (new, line) in self.added.iter().enumerate() {
            places.entry(line.code).or_default().push(new);
        }
        let mut runs = Vec::new();
        // How far the runs with this distance between their two sides already go.
        let mut ends: HashMap<isize, usize> = HashMap::new();
        for (old, line) in self.removed.iter().enumerate() {
            if line.letters == 0 {
                continue;
            }
            let Some(places) = places.get(line.code) else {
                continue;
            };
            // Such as `return;`. It is still found as a part of the code around it.
            if places.len() > most_places {
                continue;
            }
            for &new in places {
                let end = ends.entry(new as isize - old as isize).or_default();
                if old < *end {
                    continue;
                }
                let run = self.widen(old, new);
                *end = run.old + run.count;
                runs.extend(self.without_empty_ends(run));
            }
        }
        runs
    }

    fn widen(&self, old: usize, new: usize) -> Run {
        let (old_block, new_block) = (self.removed[old].block, self.added[new].block);
        let fits = |old: usize, new: usize| {
            self.removed
                .get(old)
                .is_some_and(|line| line.block == old_block)
                && self
                    .added
                    .get(new)
                    .is_some_and(|line| line.block == new_block)
                && self.is_same(old, new)
        };
        let before = (1..=old.min(new))
            .take_while(|distance| fits(old - distance, new - distance))
            .count();
        let after = (1..)
            .take_while(|distance| fits(old + distance, new + distance))
            .count();
        Run {
            old: old - before,
            new: new - before,
            count: before + 1 + after,
        }
    }

    /// Null when nothing is left.
    fn without_empty_ends(&self, run: Run) -> Option<Run> {
        let is_empty = |position: &usize| self.removed[run.old + position].code.is_empty();
        let first = (0..run.count).find(|position| !is_empty(position))?;
        let last = (0..run.count).rfind(|position| !is_empty(position))?;
        Some(Run {
            old: run.old + first,
            new: run.new + first,
            count: last - first + 1,
        })
    }

    fn letters_in(&self, run: &Run) -> usize {
        let lines = &self.removed[run.old..run.old + run.count];
        lines.iter().map(|line| line.letters).sum()
    }

    /// A few short lines are often the same by chance.
    fn is_surely_moved(&self, run: &Run, settings: &MovedCodeSettings) -> bool {
        let lines = &self.removed[run.old..run.old + run.count];
        let filled = lines.iter().filter(|line| !line.code.is_empty()).count();
        filled >= settings.lines && self.letters_in(run) >= settings.letters
    }

    fn blocks_of(&self, run: &Run) -> (usize, usize) {
        (self.removed[run.old].block, self.added[run.new].block)
    }
}

impl Run {
    fn part(&self, start: usize, end: usize) -> Self {
        Self {
            old: self.old + start,
            new: self.new + start,
            count: end - start,
        }
    }

    /// Whether the other run comes after this one on both sides, with at most this many lines between them.
    fn is_shortly_before(&self, other: &Self, lines_between: usize) -> bool {
        let is_close = |end: usize, start: usize| (end..=end + lines_between).contains(&start);
        is_close(self.old + self.count, other.old) && is_close(self.new + self.count, other.new)
    }
}

impl Taken {
    fn is_free(&self, run: &Run, position: usize) -> bool {
        !self.removed[run.old + position] && !self.added[run.new + position]
    }

    fn take(&mut self, run: &Run) {
        self.removed[run.old..run.old + run.count].fill(true);
        self.added[run.new..run.new + run.count].fill(true);
    }

    fn free_parts(&self, run: &Run) -> Vec<Run> {
        let mut parts = Vec::new();
        let mut start = 0;
        for position in 0..=run.count {
            if position < run.count && self.is_free(run, position) {
                continue;
            }
            if position > start {
                parts.push(run.part(start, position));
            }
            start = position + 1;
        }
        parts
    }
}

/// The runs with the most code first, and then what is left of the others. Short runs only count right beside a
/// longer one.
fn choose_runs(lines: &ChangedLines, settings: &MovedCodeSettings) -> Vec<Run> {
    let in_order = |run: Run| {
        let is_same_file = lines.removed[run.old].file == lines.added[run.new].file;
        (
            lines.letters_in(&run),
            run.count,
            is_same_file,
            Reverse(run.old),
            Reverse(run.new),
        )
    };
    let mut taken = Taken {
        removed: vec![false; lines.removed.len()],
        added: vec![false; lines.added.len()],
    };
    let mut waiting: BinaryHeap<_> = lines
        .find_runs(settings.most_places)
        .into_iter()
        .map(in_order)
        .collect();
    let mut chosen: HashMap<(usize, usize), Vec<Run>> = HashMap::new();
    let mut short = Vec::new();
    while let Some((_, count, _, Reverse(old), Reverse(new))) = waiting.pop() {
        let run = Run { old, new, count };
        let parts = taken.free_parts(&run);
        if parts != [run] {
            let parts = parts.into_iter();
            waiting.extend(
                parts
                    .filter_map(|part| lines.without_empty_ends(part))
                    .map(in_order),
            );
        } else if lines.is_surely_moved(&run, settings) {
            taken.take(&run);
            chosen.entry(lines.blocks_of(&run)).or_default().push(run);
        } else {
            short.push(run);
        }
    }

    // A short run can lie beside another short one, so this goes on until nothing fits any more.
    loop {
        let count_before = short.len();
        short.retain(|run| {
            let Some(beside) = chosen.get_mut(&lines.blocks_of(run)) else {
                return false;
            };
            if taken.free_parts(run) != [*run] {
                return false;
            }
            let is_beside = beside.iter().any(|other| {
                run.is_shortly_before(other, settings.lines_between)
                    || other.is_shortly_before(run, settings.lines_between)
            });
            if is_beside {
                taken.take(run);
                beside.push(*run);
            }
            !is_beside
        });
        if short.len() == count_before {
            break;
        }
    }
    chosen.into_values().flatten().collect()
}

/// Runs that moved together, in the order of the removed code.
fn join_runs(lines: &ChangedLines, mut runs: Vec<Run>, lines_between: usize) -> Vec<Vec<Run>> {
    runs.sort_by_key(|run| run.old);
    let mut joined: Vec<Vec<Run>> = Vec::new();
    for run in runs {
        let fits = |before: &Run| {
            lines.blocks_of(before) == lines.blocks_of(&run)
                && before.is_shortly_before(&run, lines_between)
        };
        match joined.last_mut() {
            Some(together) if together.last().is_some_and(fits) => together.push(run),
            _ => joined.push(vec![run]),
        }
    }
    joined
}
