//! Splits changes into a handful of groups to review one by one, worked out from the code itself.

mod changed_file;
mod cluster;
mod mentions;
mod order;
mod quiet;

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::arrangement::ArrangedGroup;
use crate::changes::FileChange;
use crate::groups::changed_file::{ChangedFile, FileKind};
use crate::groups::cluster::{Bundles, Sources, join_bundles};
use crate::groups::mentions::Mentions;
use crate::groups::order::{Uses, put_in_order};
use crate::groups::quiet::{QuietFiles, QuietReason};
use crate::index::Index;
use crate::settings::{FileKinds, Settings};

/// Files to read as one piece. Every changed file is in exactly one group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub kind: GroupKind,
    /// The files it is about, without their endings, or the title an AI tool gave it. Empty for anything but code.
    pub names: Vec<String>,
    /// What an AI tool wrote about it.
    pub note: Option<String>,
    /// How many files are not in the names. Tests don't count.
    pub unnamed_files: usize,
    /// Where most of it is.
    pub folder: String,
    /// In the order to read them: what uses something before it, and tests after their code.
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GroupKind {
    /// Small, and easy to miss between the code.
    Settings,
    /// Put together by an AI tool.
    Arranged,
    Code,
    OtherTests,
    /// Such as pictures.
    Assets,
    Docs,
    Translations,
    /// The same small edit in many files.
    RepeatedEdit,
    /// Only comments, imports or layout.
    NoCode,
    Generated,
}

/// Everything to review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grouping {
    pub groups: Vec<Group>,
    /// Files a reader should not overlook: changes to the database, wherever they are grouped, and settings. Never up to
    /// an AI tool.
    pub easy_to_miss: Vec<String>,
}

/// Uses the arranged groups as far as their files are still changed. All other files get groups of our own.
pub fn group_changes(
    index: &Index,
    changes: &[FileChange],
    settings: &Settings,
    arranged: &[ArrangedGroup],
) -> Grouping {
    let own_groups = group_by_code(index, changes.iter().collect(), settings);
    let easy_to_miss = find_easy_to_miss(&own_groups, &settings.file_kinds);
    let changed: HashSet<&str> = changes.iter().map(|change| change.path.as_str()).collect();
    let arranged: Vec<Group> = arranged
        .iter()
        .filter_map(|group| keep_changed(group, &changed))
        .collect();
    if arranged.is_empty() {
        return Grouping {
            groups: own_groups,
            easy_to_miss,
        };
    }

    let taken: HashSet<&String> = arranged.iter().flat_map(|group| &group.paths).collect();
    let rest = changes
        .iter()
        .filter(|change| !taken.contains(&change.path))
        .collect();
    let (easy, others): (Vec<Group>, Vec<Group>) = group_by_code(index, rest, settings)
        .into_iter()
        .partition(|group| group.kind == GroupKind::Settings);
    Grouping {
        groups: easy.into_iter().chain(arranged).chain(others).collect(),
        easy_to_miss,
    }
}

/// Null when none of its files is changed any more.
fn keep_changed(group: &ArrangedGroup, changed: &HashSet<&str>) -> Option<Group> {
    let paths: Vec<String> = group
        .paths
        .iter()
        .filter(|path| changed.contains(path.as_str()))
        .cloned()
        .collect();
    (!paths.is_empty()).then(|| Group {
        kind: GroupKind::Arranged,
        names: vec![group.title.clone()],
        note: group.note.clone(),
        unnamed_files: 0,
        folder: String::new(),
        paths,
    })
}

fn group_by_code(index: &Index, mut changes: Vec<&FileChange>, settings: &Settings) -> Vec<Group> {
    let grouping = &settings.grouping;
    // Not in the order of the last edit, or the groups would move while someone works.
    changes.sort_by(|one, other| one.path.cmp(&other.path));
    let files: Vec<ChangedFile> = changes
        .iter()
        .map(|change| ChangedFile::read(change, index, settings))
        .collect();
    let quiet = QuietFiles::find(&files, index, &grouping.repeated_edits);
    let is_quiet: Vec<bool> = quiet.reasons.iter().map(Option::is_some).collect();
    let mentions = Mentions::find(&files, &changes, &is_quiet, index, grouping);
    let sources = Sources {
        files: &files,
        mentions: &mentions,
        index,
        settings: grouping,
        is_live: is_quiet.iter().map(|is_quiet| !is_quiet).collect(),
        sizes: files
            .iter()
            .zip(&quiet.quiet_lines)
            .map(|(file, quiet_lines)| file.line_count - quiet_lines)
            .collect(),
    };
    let bundles = Bundles::find(&sources);
    let mut code_groups = join_bundles(&sources, &bundles);
    code_groups.retain(|group| group.iter().any(|&number| !files[number].is_test()));

    let order = order_groups(&code_groups, &sources, &settings.file_kinds);
    let mut groups: Vec<Group> = order
        .iter()
        .map(|&number| {
            let members = order_files(&code_groups[number], &sources, &bundles);
            describe(&members, &sources)
        })
        .collect();

    let grouped: HashSet<usize> = code_groups.into_iter().flatten().collect();
    groups.extend(group_the_rest(&files, &quiet, &grouped));
    // Settings first.
    groups.sort_by_key(|group| group.kind != GroupKind::Settings);
    groups
}

fn find_easy_to_miss(groups: &[Group], kinds: &FileKinds) -> Vec<String> {
    let is_migration = |path: &&String| kinds.migrations.is_match(path);
    let paths_of = |is_wanted: fn(GroupKind) -> bool| {
        groups
            .iter()
            .filter(move |group| is_wanted(group.kind))
            .flat_map(|group| &group.paths)
    };
    paths_of(|kind| !matches!(kind, GroupKind::Settings | GroupKind::Generated))
        .filter(is_migration)
        .chain(paths_of(|kind| kind == GroupKind::Settings))
        .cloned()
        .collect()
}

fn order_groups(groups: &[Vec<usize>], sources: &Sources, kinds: &FileKinds) -> Vec<usize> {
    let mut group_of = HashMap::new();
    for (number, group) in groups.iter().enumerate() {
        group_of.extend(group.iter().map(|&file| (file, number)));
    }
    let mut uses = Uses::new();
    for ((from, to), strength) in sources.mentions.all() {
        let (Some(&one), Some(&other)) = (group_of.get(&from), group_of.get(&to)) else {
            continue;
        };
        if one == other || sources.files[from].is_test() {
            continue;
        }
        *uses.entry((one, other)).or_default() += strength;
    }
    let first_file = |group: &Vec<usize>| &sources.files[group[0]];
    let names: Vec<&str> = groups.iter().map(|group| first_file(group).path).collect();
    let sides: Vec<&str> = groups
        .iter()
        .map(|group| first_file(group).top_folder())
        .collect();
    let starts_first = |side: &str| kinds.screen_folders.is_match(side);
    put_in_order(
        &names,
        &sides,
        starts_first,
        &uses,
        sources.settings.pull_of_last,
    )
}

fn order_files(group: &[usize], sources: &Sources, bundles: &Bundles) -> Vec<usize> {
    let (tests, code): (Vec<usize>, Vec<usize>) = group
        .iter()
        .partition(|&&number| sources.files[number].is_test());
    let names: Vec<&str> = code
        .iter()
        .map(|&number| sources.files[number].path)
        .collect();
    let mut uses = Uses::new();
    for (one, &from) in code.iter().enumerate() {
        for (other, &to) in code.iter().enumerate() {
            let strength = sources.mentions.strength(from, to);
            if one != other && strength > 0. {
                uses.insert((one, other), strength);
            }
        }
    }
    let order = put_in_order(
        &names,
        &vec![""; names.len()],
        |_| false,
        &uses,
        sources.settings.pull_of_last,
    );
    let mut files = Vec::new();
    for number in order.into_iter().map(|position| code[position]) {
        files.push(number);
        let own_tests = tests
            .iter()
            .filter(|test| bundles.subject_of_test.get(test) == Some(&number));
        files.extend(own_tests);
    }
    let without_subject: Vec<usize> = tests
        .into_iter()
        .filter(|test| !files.contains(test))
        .collect();
    files.extend(without_subject);
    files
}

fn describe(members: &[usize], sources: &Sources) -> Group {
    let mut lines_by_name: BTreeMap<&str, usize> = BTreeMap::new();
    let code: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&number| !sources.files[number].is_test())
        .collect();
    for &number in &code {
        *lines_by_name
            .entry(sources.files[number].stem())
            .or_default() += sources.sizes[number];
    }
    let all_lines: usize = lines_by_name.values().sum();
    let mut names: Vec<(&str, usize)> = lines_by_name.into_iter().collect();
    names.sort_by_key(|&(name, lines)| (Reverse(lines), name));
    let is_one_file = names.first().is_some_and(|(_, lines)| {
        *lines as f64 > sources.settings.names.share_of_one_file * all_lines as f64
    });
    let count = match names.len() {
        _ if is_one_file => 1,
        // "and 1 more" is no shorter than the name itself.
        3 => 3,
        _ => 2,
    };
    let unnamed_files = names.len().saturating_sub(count);
    names.truncate(count);
    Group {
        kind: GroupKind::Code,
        names: names.into_iter().map(|(name, _)| name.to_owned()).collect(),
        note: None,
        unnamed_files,
        folder: find_folder(&code, sources),
        paths: members
            .iter()
            .map(|&number| sources.files[number].path.to_owned())
            .collect(),
    }
}

/// The deepest folder most of the group is in, without the folders every changed file shares.
fn find_folder(code: &[usize], sources: &Sources) -> String {
    let naming = &sources.settings.names;
    let all_code: Vec<Vec<&str>> = sources
        .files
        .iter()
        .enumerate()
        .filter(|(number, file)| file.is_code() && sources.is_live[*number])
        .map(|(_, file)| file.folders())
        .collect();
    let is_common = |side: &str, folder: &str| {
        let on_side = all_code
            .iter()
            .filter(|folders| folders.first() == Some(&side));
        let (count, count_with) = on_side.fold((0, 0), |(count, count_with), folders| {
            (
                count + 1,
                count_with + usize::from(folders.contains(&folder)),
            )
        });
        count >= naming.fewest_files_for_common_folder
            && count_with as f64 >= naming.share_of_common_folder * count as f64
    };
    let sides: HashSet<&str> = all_code
        .iter()
        .filter_map(|folders| folders.first().copied())
        .collect();

    let mut lines_in: BTreeMap<Vec<&str>, usize> = BTreeMap::new();
    let mut all_lines = 0;
    for &number in code {
        let folders = sources.files[number].folders();
        let side = folders.first().copied().unwrap_or_default();
        let telling: Vec<&str> = folders
            .iter()
            .enumerate()
            .filter(|(depth, folder)| {
                if *depth == 0 {
                    sides.len() > 1
                } else {
                    !is_common(side, folder)
                }
            })
            .map(|(_, folder)| *folder)
            .collect();
        all_lines += sources.sizes[number];
        for depth in 1..=telling.len() {
            *lines_in.entry(telling[..depth].to_vec()).or_default() += sources.sizes[number];
        }
    }
    lines_in
        .into_iter()
        .filter(|(_, lines)| *lines as f64 >= naming.share_of_folder * all_lines as f64)
        .max_by_key(|(folders, _)| folders.len())
        .map(|(folders, _)| folders.join("/"))
        .unwrap_or_default()
}

fn group_the_rest(
    files: &[ChangedFile],
    quiet: &QuietFiles,
    grouped: &HashSet<usize>,
) -> Vec<Group> {
    let mut paths_by_kind: BTreeMap<GroupKind, Vec<String>> = BTreeMap::new();
    for (number, file) in files.iter().enumerate() {
        if grouped.contains(&number) {
            continue;
        }
        let kind = match (quiet.reasons[number], file.kind) {
            (Some(QuietReason::RepeatedEdit), _) => GroupKind::RepeatedEdit,
            (Some(QuietReason::NoCode), _) => GroupKind::NoCode,
            (None, FileKind::Generated) => GroupKind::Generated,
            (None, FileKind::Translations) => GroupKind::Translations,
            (None, FileKind::Asset) => GroupKind::Assets,
            (None, FileKind::Docs) => GroupKind::Docs,
            (None, FileKind::Settings) => GroupKind::Settings,
            // Only tests without code can be left.
            (None, FileKind::Test | FileKind::Code | FileKind::BesideCode) => GroupKind::OtherTests,
        };
        paths_by_kind
            .entry(kind)
            .or_default()
            .push(file.path.to_owned());
    }
    paths_by_kind
        .into_iter()
        .map(|(kind, paths)| Group {
            kind,
            names: Vec::new(),
            note: None,
            unnamed_files: 0,
            folder: String::new(),
            paths,
        })
        .collect()
}

/// The place of each group in the order to read them, from 1. Only code and arranged groups have one.
pub fn number_groups(groups: &[Group]) -> Vec<Option<usize>> {
    let mut count = 0;
    groups
        .iter()
        .map(|group| {
            let has_order = matches!(group.kind, GroupKind::Code | GroupKind::Arranged);
            count += usize::from(has_order);
            has_order.then_some(count)
        })
        .collect()
}

/// From `start` to the end and then from the first. Nobody has to read generated files.
pub fn find_next_to_review(
    groups: &[Group],
    start: usize,
    is_reviewed: impl Fn(usize) -> bool,
) -> Option<usize> {
    let count = groups.len();
    (0..count)
        .map(|distance| (start + distance) % count)
        .find(|&number| groups[number].kind != GroupKind::Generated && !is_reviewed(number))
}
