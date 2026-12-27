//! Puts files that belong together in groups small enough to keep in your head.

use std::collections::{BTreeMap, HashMap};

use crate::groups::changed_file::{ChangedFile, FileKind};
use crate::groups::mentions::Mentions;
use crate::index::Index;
use crate::settings::{GroupingSettings, Likeness};

/// Files that are never split, the one it is about first.
pub(super) struct Bundles {
    pub all: Vec<Vec<usize>>,
    /// The code each test is about.
    pub subject_of_test: HashMap<usize, usize>,
}

pub(super) struct Sources<'a> {
    pub files: &'a [ChangedFile<'a>],
    pub mentions: &'a Mentions,
    pub index: &'a Index,
    pub settings: &'a GroupingSettings,
    /// Files that are not taken out because every edit in them is quiet.
    pub is_live: Vec<bool>,
    /// Changed lines that are worth reading.
    pub sizes: Vec<usize>,
}

impl Bundles {
    pub fn find(sources: &Sources) -> Self {
        let files = sources.files;
        let live: Vec<usize> = (0..files.len())
            .filter(|&number| {
                let kind = files[number].kind;
                let can_be_grouped =
                    matches!(kind, FileKind::Code | FileKind::Test | FileKind::BesideCode);
                sources.is_live[number] && can_be_grouped
            })
            .collect();
        let mut code_by_stem: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for &number in live.iter().filter(|&&number| files[number].is_code()) {
            code_by_stem
                .entry(files[number].stem())
                .or_default()
                .push(number);
        }

        let mut leaders = Leaders::new(files.len());
        let mut subject_of_test = HashMap::new();
        for &number in &live {
            let leader = match files[number].kind {
                FileKind::BesideCode => find_code_beside(number, sources, &code_by_stem),
                FileKind::Test => find_subject(number, sources, &live, &code_by_stem),
                _ => None,
            };
            let Some(leader) = leader else {
                continue;
            };
            leaders.follow(number, leader);
            if files[number].is_test() {
                subject_of_test.insert(number, leader);
            }
        }
        for (interface, class) in find_only_implementations(sources, &live) {
            leaders.follow(interface, class);
        }

        let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &number in &live {
            members
                .entry(leaders.find(number))
                .or_default()
                .push(number);
        }
        let all = members
            .into_iter()
            .map(|(leader, mut bundle)| {
                bundle.sort_by_key(|&number| (number != leader, files[number].path));
                bundle
            })
            .collect();
        Self {
            all,
            subject_of_test,
        }
    }
}

/// Who each file goes with, followed up to a file that goes with no other.
struct Leaders(Vec<usize>);

impl Leaders {
    fn new(count: usize) -> Self {
        Self((0..count).collect())
    }

    fn find(&self, mut number: usize) -> usize {
        while self.0[number] != number {
            number = self.0[number];
        }
        number
    }

    fn follow(&mut self, number: usize, leader: usize) {
        let own_leader = self.find(number);
        self.0[own_leader] = self.find(leader);
    }
}

fn find_code_beside(
    number: usize,
    sources: &Sources,
    code_by_stem: &BTreeMap<&str, Vec<usize>>,
) -> Option<usize> {
    let file = &sources.files[number];
    let same_name = code_by_stem.get(file.stem()).into_iter().flatten().copied();
    same_name
        .into_iter()
        .find(|&code| sources.files[code].folders() == file.folders())
        .or_else(|| sources.mentions.class_of_script.get(&number).copied())
}

/// By name when there is one like it, and otherwise the code the test clearly uses most.
fn find_subject(
    test: usize,
    sources: &Sources,
    live: &[usize],
    code_by_stem: &BTreeMap<&str, Vec<usize>>,
) -> Option<usize> {
    let settings = &sources.settings.tests;
    // `ViewerServiceTest` is about `ViewerServiceImpl`.
    let is_named_after = |test_name: &str, stem: &str| {
        let ending = settings.implementation_ending.as_str();
        test_name.starts_with(stem.strip_suffix(ending).unwrap_or(stem))
    };
    let test_name = sources.files[test].stem();
    let by_name = code_by_stem
        .iter()
        .filter(|(stem, _)| stem.len() >= settings.shortest_name && is_named_after(test_name, stem))
        .max_by_key(|(stem, _)| stem.len());
    if let Some((_, code)) = by_name {
        return code.iter().copied().reduce(|best, one| {
            let is_closer = how_close(sources, test, one) > how_close(sources, test, best);
            if is_closer { one } else { best }
        });
    }

    let mut used: Vec<(f64, usize)> = live
        .iter()
        .filter(|&&code| sources.files[code].is_code())
        .map(|&code| (sources.mentions.strength(test, code), code))
        .filter(|(strength, _)| *strength > 0.)
        .collect();
    used.sort_by(|one, other| other.0.total_cmp(&one.0));
    match used.as_slice() {
        [(_, only)] => Some(*only),
        [(most, code), (next, _), ..] if *most >= settings.clearly_more * next => Some(*code),
        _ => None,
    }
}

/// Between files with the same name: `orders.service.spec.ts` is about `orders.service.ts`, not about
/// `orders.controller.ts`. After that the closest folder counts.
fn how_close(sources: &Sources, test: usize, code: usize) -> (usize, f64) {
    let (test, code) = (&sources.files[test], &sources.files[code]);
    let parts = test.name().split('.').zip(code.name().split('.'));
    let same_parts = parts.take_while(|(one, other)| one == other).count();
    let by_folder = compare_folders(test, code, &sources.settings.likeness);
    (same_parts, by_folder)
}

fn find_only_implementations(sources: &Sources, live: &[usize]) -> Vec<(usize, usize)> {
    let symbols_of = |number: usize| sources.index.files().get(sources.files[number].path);
    let code: Vec<usize> = live
        .iter()
        .copied()
        .filter(|&number| sources.files[number].is_code())
        .collect();
    let mut declaring: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut inheriting: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for &number in &code {
        let Some(symbols) = symbols_of(number) else {
            continue;
        };
        for declared in &symbols.types {
            declaring.entry(&declared.name).or_default().push(number);
        }
        for inheritance in &symbols.inheritances {
            inheriting
                .entry(&inheritance.parent)
                .or_default()
                .push(number);
        }
    }
    inheriting
        .into_iter()
        .filter_map(|(parent, children)| {
            match (declaring.get(parent)?.as_slice(), children.as_slice()) {
                ([interface], [class]) if interface != class => Some((*interface, *class)),
                _ => None,
            }
        })
        .collect()
}

/// Joins the two groups that are most alike, again and again, until nothing fits any more.
pub(super) fn join_bundles(sources: &Sources, bundles: &Bundles) -> Vec<Vec<usize>> {
    let sizes: Vec<f64> = bundles
        .all
        .iter()
        .map(|bundle| {
            let code = bundle
                .iter()
                .filter(|&&number| !sources.files[number].is_test());
            code.map(|&number| sources.sizes[number]).sum::<usize>() as f64
        })
        .collect();
    let size = &sources.settings.size;
    let limit = (sizes.iter().sum::<f64>() / size.groups_to_aim_for)
        .min(size.largest_limit)
        .max(size.smallest_limit);
    let mut joining = Joining::new(sources, bundles, sizes, limit);

    while let Some((one, other)) = joining.find_most_alike() {
        joining.join(one, other);
    }
    while let Some((small, neighbour)) = joining.find_small() {
        joining.join(neighbour, small);
    }
    joining
        .groups
        .into_iter()
        .flatten()
        .map(|group| {
            let members = group
                .bundles
                .iter()
                .flat_map(|&bundle| &bundles.all[bundle]);
            members.copied().collect()
        })
        .collect()
}

struct Group {
    bundles: Vec<usize>,
    size: f64,
}

/// How alike two groups are, kept up to date while groups are joined.
#[derive(Clone, Copy, Default)]
struct Alike {
    sum: f64,
    strongest: f64,
}

struct Joining<'a> {
    settings: &'a GroupingSettings,
    /// Null once a group went into another one.
    groups: Vec<Option<Group>>,
    likeness: Vec<Vec<Alike>>,
    limit: f64,
}

impl<'a> Joining<'a> {
    fn new(sources: &Sources<'a>, bundles: &Bundles, sizes: Vec<f64>, limit: f64) -> Self {
        let settings = sources.settings;
        let count = bundles.all.len();
        let mut bundle_of = HashMap::new();
        for (number, bundle) in bundles.all.iter().enumerate() {
            bundle_of.extend(bundle.iter().map(|&file| (file, number)));
        }
        let mut mentioned = vec![vec![0.; count]; count];
        for ((from, to), strength) in sources.mentions.all() {
            let (Some(&one), Some(&other)) = (bundle_of.get(&from), bundle_of.get(&to)) else {
                continue;
            };
            if one == other {
                continue;
            }
            let weight = if sources.files[from].is_test() {
                settings.likeness.weight_of_test
            } else {
                1.
            };
            mentioned[one][other] += strength * weight;
            mentioned[other][one] += strength * weight;
        }

        let file_of = |bundle: usize| &sources.files[bundles.all[bundle][0]];
        let likeness = (0..count)
            .map(|one| {
                (0..count)
                    .map(|other| {
                        let by_mention = 1. - f64::exp(-mentioned[one][other]);
                        let by_folder =
                            compare_folders(file_of(one), file_of(other), &settings.likeness);
                        let is_across =
                            file_of(one).is_on_screen_side != file_of(other).is_on_screen_side;
                        let weight = if is_across {
                            settings.likeness.weight_across_sides
                        } else {
                            1.
                        };
                        let alike = (by_folder + by_mention) / 2. * weight;
                        Alike {
                            sum: alike,
                            strongest: alike,
                        }
                    })
                    .collect()
            })
            .collect();
        let groups = sizes
            .into_iter()
            .enumerate()
            .map(|(bundle, size)| {
                Some(Group {
                    bundles: vec![bundle],
                    size,
                })
            })
            .collect();
        Self {
            settings,
            groups,
            likeness,
            limit,
        }
    }

    fn compare(&self, one: usize, other: usize, room: f64) -> Option<f64> {
        let (first, second) = (self.groups[one].as_ref()?, self.groups[other].as_ref()?);
        let count = (first.bundles.len() + second.bundles.len()) as f64;
        if first.size + second.size > self.limit * room
            || count > self.settings.size.most_files * room
        {
            return None;
        }
        let likeness = self.likeness[one][other];
        let average = likeness.sum / (first.bundles.len() * second.bundles.len()) as f64;
        let weight = self.settings.likeness.weight_of_average;
        Some(weight * average + (1. - weight) * likeness.strongest)
    }

    fn find_most_alike(&self) -> Option<(usize, usize)> {
        let count = self.groups.len();
        let mut best = (self.settings.likeness.least, None);
        for one in 0..count {
            for other in one + 1..count {
                let Some(alike) = self.compare(one, other, 1.) else {
                    continue;
                };
                // The first pair wins a tie, so the same change always gives the same groups.
                let is_better = alike > best.0 || (best.1.is_none() && alike >= best.0);
                if is_better {
                    best = (alike, Some((one, other)));
                }
            }
        }
        best.1
    }

    /// The smallest group with a neighbour that has room for it.
    fn find_small(&self) -> Option<(usize, usize)> {
        let (limits, likeness) = (&self.settings.size, &self.settings.likeness);
        let size_of = |number: usize| self.groups[number].as_ref().map(|group| group.size);
        let mut small: Vec<usize> = (0..self.groups.len())
            .filter(|&number| size_of(number).is_some_and(|size| size < limits.small_group))
            .collect();
        small.sort_by(|&one, &other| {
            let size = |number| size_of(number).unwrap_or_default();
            size(one).total_cmp(&size(other)).then(one.cmp(&other))
        });
        small.into_iter().find_map(|number| {
            let neighbours = (0..self.groups.len()).filter(|&other| other != number);
            neighbours
                .filter_map(|other| {
                    Some((self.compare(number, other, limits.room_for_small)?, other))
                })
                .filter(|(alike, _)| *alike > likeness.least_for_small)
                .max_by(|one, other| one.0.total_cmp(&other.0).then(other.1.cmp(&one.1)))
                .map(|(_, neighbour)| (number, neighbour))
        })
    }

    fn join(&mut self, into: usize, from: usize) {
        let Some(gone) = self.groups[from].take() else {
            return;
        };
        if let Some(group) = &mut self.groups[into] {
            group.bundles.extend(gone.bundles);
            group.size += gone.size;
        }
        for other in 0..self.groups.len() {
            let added = self.likeness[from][other];
            let likeness = &mut self.likeness[into][other];
            likeness.sum += added.sum;
            likeness.strongest = likeness.strongest.max(added.strongest);
            self.likeness[other][into] = self.likeness[into][other];
        }
    }
}

/// 1 for the same folder, less for every step between them, 0 without a shared folder.
fn compare_folders(one: &ChangedFile, other: &ChangedFile, settings: &Likeness) -> f64 {
    let folders_of = |file: &ChangedFile| -> Vec<String> {
        let folders = file.folders().into_iter();
        folders
            .map(str::to_owned)
            .filter(|folder| !settings.layout_folders.contains(folder))
            .collect()
    };
    let (one, other) = (folders_of(one), folders_of(other));
    let shared = one
        .iter()
        .zip(&other)
        .take_while(|(one, other)| one == other)
        .count();
    if shared == 0 {
        // Everything in the top folder is together, as in a small project.
        return if one.is_empty() && other.is_empty() {
            1.
        } else {
            0.
        };
    }
    let steps = one.len() + other.len() - 2 * shared;
    settings
        .by_folder_steps
        .get(steps)
        .copied()
        .unwrap_or_default()
}
