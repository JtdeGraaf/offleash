//! Works out which rows the lists have, for one review or for several together.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use gpui_kit::SharedString;
use offleash_core::files::{FolderRow, TreeRow, put_in_folders, search_files, show_tree};
use offleash_core::groups::{GroupPlace, find_next_to_review, join_groups};

use crate::jump::Step;
use crate::side_panel::listed::{ListedChange, ListedGroup, ListedPage, ListedPullRequest};

/// One review, as it is now.
#[derive(Clone)]
pub(super) struct ListedNow {
    /// Of the repository.
    pub(super) name: SharedString,
    pub(super) is_on_screen: bool,
    pub(super) groups: Rc<[ListedGroup]>,
    pub(super) page: ListedPage,
    pub(super) file: Option<SharedString>,
    /// Null without one.
    pub(super) pull_request: Option<ListedPullRequest>,
    pub(super) has_pages: bool,
    pub(super) changes: Rc<[ListedChange]>,
    pub(super) closed_folders: HashSet<String>,
}

/// All reviews in the list. A group of the list can have files of each of them.
pub(super) struct Listing {
    pub(super) reviews: Vec<ListedNow>,
    pub(super) groups: Vec<Vec<GroupPlace>>,
    /// The endings of the changed files.
    file_types: Vec<String>,
    /// The most lines added and removed in one file, so all rows leave the same room.
    pub(super) most_lines: (usize, usize),
}

/// One row in the review. Reviews and groups go by their place in the listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GroupRow {
    PullRequest(usize),
    Overview(usize),
    WebPages(usize),
    Group(usize),
    /// What one review has in the group above it.
    Part(GroupPlace),
    Folder(ListedFolder),
    File {
        place: GroupPlace,
        file: usize,
        depth: usize,
    },
}

/// One row in the list of changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ChangeRow {
    Repository(usize),
    GeneratedHeading,
    Folder(ListedFolder),
    Change {
        review: usize,
        change: usize,
        depth: usize,
    },
}

/// One row in the list of all files.
pub(super) enum FileRow {
    Repository(usize),
    File(usize, TreeRow),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ListedFolder {
    pub(super) review: usize,
    pub(super) path: String,
    pub(super) name: String,
    pub(super) depth: usize,
    pub(super) is_open: bool,
}

impl Listing {
    pub(super) fn new(reviews: Vec<ListedNow>) -> Self {
        let titles: Vec<Vec<_>> = reviews
            .iter()
            .map(|review| {
                let groups = review.groups.iter();
                groups
                    .map(|group| (group.kind, group.title.as_ref()))
                    .collect()
            })
            .collect();
        let groups = join_groups(&titles);
        let changes = || reviews.iter().flat_map(|review| review.changes.iter());
        let file_types: BTreeSet<String> = changes().map(|change| type_of(&change.path)).collect();
        let added = changes().map(|change| change.added).max();
        let removed = changes().map(|change| change.removed).max();
        let most_lines = (added.unwrap_or(0), removed.unwrap_or(0));
        Self {
            groups,
            file_types: file_types.into_iter().collect(),
            most_lines,
            reviews,
        }
    }

    pub(super) fn has_more_reviews(&self) -> bool {
        self.reviews.len() > 1
    }

    /// Null for a group from before the last edit.
    pub(super) fn group_at(&self, place: GroupPlace) -> Option<&ListedGroup> {
        self.reviews.get(place.review)?.groups.get(place.group)
    }

    fn parts_of(&self, group: usize) -> impl Iterator<Item = &ListedGroup> {
        let places = self.groups[group].iter();
        places.filter_map(|place| self.group_at(*place))
    }

    pub(super) fn count(&self, group: usize) -> usize {
        self.parts_of(group).map(ListedGroup::count).sum()
    }

    pub(super) fn reviewed(&self, group: usize) -> usize {
        self.parts_of(group).map(ListedGroup::reviewed).sum()
    }

    pub(super) fn is_reviewed(&self, group: usize) -> bool {
        // Generated files don't count, unless there is nothing else.
        let has_more = self.count(group) > 0;
        let mut parts = self
            .parts_of(group)
            .filter(|part| !has_more || part.count() > 0);
        parts.all(ListedGroup::is_reviewed)
    }

    pub(super) fn has_changed_since(&self, group: usize) -> bool {
        self.parts_of(group).any(ListedGroup::has_changed_since)
    }

    /// Its place in the order to read them. Null when it has none, such as for documentation.
    pub(super) fn number_of(&self, group: usize) -> Option<usize> {
        let has_number = |group: usize| self.parts_of(group).any(|part| part.number.is_some());
        has_number(group).then(|| (0..=group).filter(|&one| has_number(one)).count())
    }

    /// Where this part of a group is among the groups with an order, and how many there are.
    pub(super) fn position_of(&self, place: GroupPlace) -> Option<(usize, usize)> {
        let group = self
            .groups
            .iter()
            .position(|group| group.contains(&place))?;
        let numbers = (0..self.groups.len()).filter_map(|group| self.number_of(group));
        Some((self.number_of(group)?, numbers.count()))
    }

    fn in_order(&self) -> Vec<GroupPlace> {
        self.groups.iter().flatten().copied().collect()
    }

    /// Null after the last one. Without a group it is the first of this review.
    pub(super) fn next_after(&self, review: usize, group: Option<usize>) -> Option<GroupPlace> {
        self.after(review, group).into_iter().next()
    }

    fn after(&self, review: usize, group: Option<usize>) -> Vec<GroupPlace> {
        let order = self.in_order();
        let is_there =
            |one: &GroupPlace| one.review == review && group.is_none_or(|group| one.group == group);
        let Some(at) = order.iter().position(is_there) else {
            return Vec::new();
        };
        order[at + usize::from(group.is_some())..].to_vec()
    }

    /// The closest group in this direction with something to step to.
    pub(super) fn to_step_to(
        &self,
        review: usize,
        group: Option<usize>,
        step: Step,
    ) -> Option<GroupPlace> {
        let has_stop =
            |place: &GroupPlace| self.group_at(*place).is_some_and(ListedGroup::has_stop);
        let after = self.after(review, group);
        match step {
            Step::Next => after.into_iter().find(has_stop),
            Step::Previous => {
                let order = self.in_order();
                let at = (order.len() - after.len()).saturating_sub(1);
                order[..at].iter().rev().copied().find(has_stop)
            }
        }
    }

    /// Whether a group in any of the reviews still has files to review.
    pub(super) fn has_files_to_review(&self) -> bool {
        (0..self.groups.len()).any(|group| self.reviewed(group) < self.count(group))
    }

    pub(super) fn previous_before(&self, place: GroupPlace) -> Option<GroupPlace> {
        let order = self.in_order();
        let at = order.iter().position(|one| *one == place)?;
        order.get(at.checked_sub(1)?).copied()
    }

    /// Goes on from `place`, or else after the last group that is reviewed, so not back to one that was left for later.
    pub(super) fn next_to_review(&self, place: Option<GroupPlace>) -> Option<GroupPlace> {
        let order = self.in_order();
        let is_reviewed = |at: usize| {
            self.group_at(order[at])
                .is_some_and(ListedGroup::is_reviewed)
        };
        let start = match place {
            Some(place) => order.iter().position(|one| *one == place),
            None => (0..order.len())
                .rev()
                .find(|&at| is_reviewed(at))
                .map(|last| last + 1),
        };
        let kinds: Vec<_> = order
            .iter()
            .filter_map(|place| self.group_at(*place))
            .map(|group| group.kind)
            .collect();
        let next = find_next_to_review(&kinds, start.unwrap_or(0), is_reviewed)?;
        Some(order[next])
    }

    /// The part of a group to open after a click on the whole group.
    pub(super) fn first_to_read(&self, group: usize) -> Option<GroupPlace> {
        let places = &self.groups[group];
        let to_review = places.iter().find(|place| {
            let part = self.group_at(**place);
            part.is_some_and(|part| !part.is_reviewed())
        });
        to_review.or(places.first()).copied()
    }

    pub(super) fn is_file_on_screen(&self, review: usize, path: &str) -> bool {
        let review = &self.reviews[review];
        review.is_on_screen && review.file.as_deref() == Some(path)
    }

    /// Null on another page than that of a group.
    pub(super) fn shown_group(&self) -> Option<GroupPlace> {
        let review = self.reviews.iter().position(|review| review.is_on_screen)?;
        match self.reviews[review].page {
            ListedPage::Group(group) => Some(GroupPlace { review, group }),
            _ => None,
        }
    }

    /// The files are listed under the group on screen, or under every group that has one the reader searches for.
    pub(super) fn group_rows(&self, search: &str, in_folders: bool) -> Vec<GroupRow> {
        let is_searching = !search.is_empty();
        let mut rows = Vec::new();
        if !is_searching {
            for (number, review) in self.reviews.iter().enumerate() {
                let pull_request = review.pull_request;
                rows.extend(pull_request.map(|_| GroupRow::PullRequest(number)));
                rows.push(GroupRow::Overview(number));
                rows.extend(review.has_pages.then_some(GroupRow::WebPages(number)));
            }
        }
        let shown = self.shown_group();
        for (number, places) in self.groups.iter().enumerate() {
            let mut files = Vec::new();
            for &place in places {
                let Some(group) = self.group_at(place) else {
                    continue;
                };
                let found = (0..group.files.len())
                    .filter(|&file| is_found(&group.files[file].path, search));
                let found: Vec<usize> = found.collect();
                if found.is_empty() {
                    continue;
                }
                let deeper = usize::from(places.len() > 1);
                files.extend((deeper > 0).then_some(GroupRow::Part(place)));
                let paths = found.iter().map(|&file| group.files[file].path.as_ref());
                let listed = self.in_folders(place.review, &paths.collect::<Vec<_>>(), in_folders);
                files.extend(listed.into_iter().map(|row| match row {
                    Listed::Folder(folder) => GroupRow::Folder(ListedFolder {
                        depth: folder.depth + 1 + deeper,
                        ..folder
                    }),
                    Listed::File { file, depth } => GroupRow::File {
                        place,
                        file: found[file],
                        depth: depth + 1 + deeper,
                    },
                }));
            }
            let has_match = !files.is_empty()
                || self
                    .parts_of(number)
                    .any(|part| is_found(&part.title, search));
            if !is_searching || has_match {
                rows.push(GroupRow::Group(number));
            }
            if is_searching || shown.is_some_and(|shown| places.contains(&shown)) {
                rows.extend(files);
            }
        }
        rows
    }

    pub(super) fn change_rows(&self, search: &str, in_folders: bool) -> Vec<ChangeRow> {
        let mut rows = Vec::new();
        for (review, listed) in self.reviews.iter().enumerate() {
            let found = (0..listed.changes.len())
                .filter(|&change| is_found(&listed.changes[change].path, search));
            let (generated, written): (Vec<usize>, Vec<usize>) =
                found.partition(|&change| listed.changes[change].is_generated);
            if generated.is_empty() && written.is_empty() {
                continue;
            }
            rows.extend(
                self.has_more_reviews()
                    .then_some(ChangeRow::Repository(review)),
            );
            for (found, heading) in [
                (written, None),
                (generated, Some(ChangeRow::GeneratedHeading)),
            ] {
                rows.extend(heading.filter(|_| !found.is_empty()));
                let paths = found
                    .iter()
                    .map(|&change| listed.changes[change].path.as_ref());
                let in_folders = self.in_folders(review, &paths.collect::<Vec<_>>(), in_folders);
                rows.extend(in_folders.into_iter().map(|row| match row {
                    Listed::Folder(folder) => ChangeRow::Folder(folder),
                    Listed::File { file, depth } => ChangeRow::Change {
                        review,
                        change: found[file],
                        depth,
                    },
                }));
            }
        }
        rows
    }

    fn in_folders(&self, review: usize, paths: &[&str], in_folders: bool) -> Vec<Listed> {
        if !in_folders {
            let files = 0..paths.len();
            return files.map(|file| Listed::File { file, depth: 0 }).collect();
        }
        let rows = put_in_folders(paths, &self.reviews[review].closed_folders);
        let rows = rows.into_iter().map(|row| match row {
            FolderRow::File { file, depth } => Listed::File { file, depth },
            FolderRow::Folder {
                path,
                name,
                depth,
                is_open,
            } => Listed::Folder(ListedFolder {
                review,
                path,
                name,
                depth,
                is_open,
            }),
        });
        rows.collect()
    }

    /// The place of the ending of this file among those of all changed files.
    pub(super) fn file_type_of(&self, path: &str) -> usize {
        let wanted = type_of(path);
        let found = self.file_types.iter().position(|one| *one == wanted);
        found.unwrap_or_default()
    }
}

/// A row of files that can be in their folders.
enum Listed {
    Folder(ListedFolder),
    File { file: usize, depth: usize },
}

/// All files of each repository, with the folders that are open there.
pub(super) fn file_rows(
    repositories: &[(&[String], &HashSet<String>)],
    search: &str,
) -> Vec<FileRow> {
    let mut rows = Vec::new();
    for (review, (files, open_folders)) in repositories.iter().enumerate() {
        let found = if search.is_empty() {
            show_tree(files, open_folders)
        } else {
            search_files(files, search)
        };
        if repositories.len() > 1 && !found.is_empty() {
            rows.push(FileRow::Repository(review));
        }
        rows.extend(found.into_iter().map(|row| FileRow::File(review, row)));
    }
    rows
}

fn is_found(text: &str, search: &str) -> bool {
    let (text, search) = (text.to_lowercase(), search.to_lowercase());
    search.split_whitespace().all(|word| text.contains(word))
}

/// The ending of a file, or the whole name of one without.
fn type_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit('.').next().unwrap_or(name).to_lowercase()
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::diff::DiffFileStatus;
    use offleash_core::groups::GroupKind;
    use offleash_core::reviewed::ReviewState;

    use super::*;

    #[test]
    fn generated_files_get_one_heading_and_only_when_found() {
        let mut review = review(&[]);
        let changes = [
            ("src/Page.java", false),
            ("Cargo.lock", true),
            ("web/yarn.lock", true),
        ];
        let changes = changes.map(|(path, is_generated)| ListedChange {
            is_generated,
            ..listed(path)
        });
        review.changes = changes.into();
        let listing = Listing::new(vec![review]);
        let shown = |search: &str| -> Vec<String> {
            let rows = listing.change_rows(search, false).into_iter();
            rows.map(|row| match row {
                ChangeRow::Change { change, .. } => {
                    listing.reviews[0].changes[change].path.to_string()
                }
                other => format!("{other:?}"),
            })
            .collect()
        };

        assert_eq!(
            shown(""),
            [
                "src/Page.java",
                "GeneratedHeading",
                "Cargo.lock",
                "web/yarn.lock"
            ]
        );
        assert_eq!(shown("PAGE src"), ["src/Page.java"]);
        assert_eq!(shown("web"), ["GeneratedHeading", "web/yarn.lock"]);
    }

    #[test]
    fn the_pull_request_comes_before_the_overview() {
        let mut review = review(&[("Page", &["src/Page.java"])]);
        review.pull_request = Some(ListedPullRequest { open: 0, new: 0 });

        let rows = Listing::new(vec![review]).group_rows("", false);

        assert_eq!(rows[..2], [GroupRow::PullRequest(0), GroupRow::Overview(0)]);
    }

    #[test]
    fn files_are_listed_under_the_open_group_or_where_a_search_finds_them() {
        let mut review = review(&[
            ("Page", &["src/Page.java", "src/PageTest.java"]),
            ("Store", &["src/Store.java"]),
        ]);
        let file = |group, file| GroupRow::File {
            place: GroupPlace { review: 0, group },
            file,
            depth: 1,
        };
        let groups = [
            GroupRow::Overview(0),
            GroupRow::Group(0),
            GroupRow::Group(1),
        ];

        let listing = Listing::new(vec![review.clone()]);
        assert_eq!(listing.group_rows("", false), groups);
        assert_eq!(
            listing.group_rows("pagetest", false),
            [GroupRow::Group(0), file(0, 1)]
        );
        assert_eq!(listing.group_rows("nothing", false), []);

        review.page = ListedPage::Group(1);
        let mut with_file = groups.to_vec();
        with_file.push(file(1, 0));
        let listing = Listing::new(vec![review]);
        assert_eq!(listing.group_rows("", false), with_file);
    }

    #[test]
    fn files_can_be_in_folders_that_close() {
        let mut review = review(&[("Page", &["src/a/One.java", "src/b/Two.java"])]);
        review.page = ListedPage::Group(0);
        review.closed_folders = ["src/b".to_owned()].into();
        let listing = Listing::new(vec![review]);
        let folder = |path: &str, name: &str, depth, is_open| {
            GroupRow::Folder(ListedFolder {
                review: 0,
                path: path.to_owned(),
                name: name.to_owned(),
                depth,
                is_open,
            })
        };
        let place = GroupPlace {
            review: 0,
            group: 0,
        };

        assert_eq!(
            listing.group_rows("", true)[2..],
            [
                folder("src", "src", 1, true),
                folder("src/a", "a", 2, true),
                GroupRow::File {
                    place,
                    file: 0,
                    depth: 3
                },
                folder("src/b", "b", 2, false),
            ]
        );
    }

    #[test]
    fn a_group_goes_on_in_the_next_repository() {
        let (backend, web) = (
            GroupPlace {
                review: 0,
                group: 1,
            },
            GroupPlace {
                review: 1,
                group: 0,
            },
        );
        let first = GroupPlace {
            review: 0,
            group: 0,
        };
        let mut reviews = vec![
            review(&[("Order", &["Order.java"]), ("Discounts", &["Codes.java"])]),
            review(&[("Discounts", &["codes.ts"])]),
        ];
        reviews[1].is_on_screen = false;
        reviews[0].page = ListedPage::Group(1);
        let listing = Listing::new(reviews.clone());

        assert_eq!(listing.groups, [vec![first], vec![backend, web]]);
        assert_eq!(
            listing.group_rows("", false),
            [
                GroupRow::Overview(0),
                GroupRow::Overview(1),
                GroupRow::Group(0),
                GroupRow::Group(1),
                GroupRow::Part(backend),
                GroupRow::File {
                    place: backend,
                    file: 0,
                    depth: 2
                },
                GroupRow::Part(web),
                GroupRow::File {
                    place: web,
                    file: 0,
                    depth: 2
                },
            ]
        );
        assert_eq!(
            listing.next_after(backend.review, Some(backend.group)),
            Some(web)
        );
        assert_eq!(listing.next_after(web.review, Some(web.group)), None);
        assert_eq!(listing.next_after(0, None), Some(first));
        assert_eq!(listing.previous_before(web), Some(backend));
        assert_eq!(listing.previous_before(first), None);
        assert_eq!(listing.position_of(web), Some((2, 2)));

        let mut groups = reviews[0].groups.to_vec();
        groups[1].files[0].state = ReviewState::Reviewed;
        reviews[0].groups = groups.into();
        let listing = Listing::new(reviews);
        assert_eq!((listing.reviewed(1), listing.count(1)), (1, 2));
        assert!(!listing.is_reviewed(1));
        assert_eq!(listing.first_to_read(1), Some(web));
        assert_eq!(listing.next_to_review(Some(backend)), Some(web));
        assert_eq!(listing.next_to_review(None), Some(web));
    }

    #[test]
    fn a_group_is_reviewed_when_all_its_files_are() {
        let mut one = group("Page", &["a", "b"]);
        one.files[0].state = ReviewState::Reviewed;
        assert_eq!((one.reviewed(), one.is_reviewed()), (1, false));

        one.files[1].state = ReviewState::Reviewed;
        assert!(one.is_reviewed());
    }

    #[test]
    fn generated_files_do_not_count_unless_there_is_nothing_else() {
        let mut mixed = group("Page", &["a", "b"]);
        mixed.files[0].state = ReviewState::Reviewed;
        mixed.files[1].is_generated = true;
        assert_eq!((mixed.reviewed(), mixed.count()), (1, 1));
        assert!(mixed.is_reviewed());

        mixed.files.remove(0);
        assert_eq!((mixed.count(), mixed.is_reviewed()), (0, false));
        mixed.files[0].state = ReviewState::Reviewed;
        assert!(mixed.is_reviewed());
    }

    #[test]
    fn marks_the_file_of_the_review_on_screen() {
        let mut shown = review(&[("Cart", &["cart.rs", "total.rs"])]);
        shown.file = Some("cart.rs".into());
        let mut other = shown.clone();
        other.is_on_screen = false;

        let listing = Listing::new(vec![shown, other]);

        assert!(listing.is_file_on_screen(0, "cart.rs"));
        assert!(!listing.is_file_on_screen(0, "total.rs"));
        assert!(!listing.is_file_on_screen(1, "cart.rs"));
    }

    #[test]
    fn knows_the_most_lines_of_all_files() {
        let mut shown = review(&[]);
        let (mut long, mut old) = (listed("long.rs"), listed("old.rs"));
        (long.added, long.removed) = (1200, 3);
        (old.added, old.removed) = (0, 45);
        shown.changes = Rc::new([long, old]);

        assert_eq!(Listing::new(vec![shown]).most_lines, (1200, 45));
        assert_eq!(Listing::new(vec![review(&[])]).most_lines, (0, 0));
    }

    fn review(groups: &[(&'static str, &[&'static str])]) -> ListedNow {
        let groups = groups.iter().map(|(title, paths)| group(title, paths));
        ListedNow {
            name: "shop".into(),
            is_on_screen: true,
            groups: groups.collect(),
            page: ListedPage::Overview,
            file: None,
            pull_request: None,
            has_pages: false,
            changes: Rc::new([]),
            closed_folders: HashSet::new(),
        }
    }

    fn group(title: &'static str, paths: &[&'static str]) -> ListedGroup {
        ListedGroup {
            kind: GroupKind::Code,
            number: Some(1),
            title: title.into(),
            folder: "".into(),
            note: None,
            files: paths.iter().map(|path| listed(path)).collect(),
        }
    }

    fn listed(path: &'static str) -> ListedChange {
        ListedChange {
            path: path.into(),
            added: 1,
            removed: 0,
            state: ReviewState::ToReview,
            is_generated: false,
            status: DiffFileStatus::Modified,
            has_stop: true,
        }
    }
}
