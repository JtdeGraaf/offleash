use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::diff::{DiffFile, DiffLinePosition, DiffSide, DiffState};
use gpui_kit::{App, AppContext as _, Context, Entity, SharedString};
use offleash_core::changes::FileChange;
use offleash_core::groups::{Group, GroupKind};
use rust_i18n::t;

use crate::peek::Peek;
use crate::review::live::{GroupedChanges, LiveChanges, SinceReview, new_diff, scroll_to_top};
use crate::review::{Content, Review};
use crate::side_panel::{ListedChange, ListedGroup, ListedPage};

/// What the main part of the review shows.
pub(super) enum Page {
    /// Where to start: the settings that changed, and all groups.
    Overview,
    Group(ShownGroup),
    AllChanges,
}

/// The whole files of one group.
pub(super) struct ShownGroup {
    pub(super) number: usize,
    pub(super) diff: Entity<DiffState>,
}

/// A file with what changed in it, shown on the overview because it is easy to miss.
pub(super) struct EasyToMiss {
    pub(super) path: SharedString,
    /// Whether it is in the group of settings, which has its own row there.
    pub(super) is_setting: bool,
    pub(super) lines: Vec<SharedString>,
    pub(super) hidden_lines: usize,
}

impl Page {
    pub(super) fn listed(&self) -> ListedPage {
        match self {
            Self::Overview => ListedPage::Overview,
            Self::Group(shown) => ListedPage::Group(shown.number),
            Self::AllChanges => ListedPage::AllChanges,
        }
    }
}

impl LiveChanges {
    /// Null on the overview.
    pub(super) fn shown_diff(&self) -> Option<&Entity<DiffState>> {
        match &self.page {
            Page::Overview => None,
            Page::Group(shown) => Some(&shown.diff),
            Page::AllChanges => Some(&self.diff),
        }
    }

    pub(super) fn diffs(&self) -> impl Iterator<Item = &Entity<DiffState>> {
        let group = match &self.page {
            Page::Group(shown) => Some(&shown.diff),
            Page::Overview | Page::AllChanges => None,
        };
        [&self.diff].into_iter().chain(group)
    }

    /// Whether the peek opens under its line, or below the changes because the line is not on this page.
    pub(super) fn has_room_under(&self, peek: &Peek, cx: &App) -> bool {
        match (&peek.under, self.shown_diff()) {
            (Some(line), Some(diff)) => diff.read(cx).has_line(line),
            _ => false,
        }
    }

    pub(super) fn group_of(&self, path: &str) -> Option<usize> {
        self.groups
            .iter()
            .position(|group| group.paths.iter().any(|one| one == path))
    }

    pub(super) fn list_groups(&self, changes: &[ListedChange]) -> Rc<[ListedGroup]> {
        let by_path: HashMap<&str, &ListedChange> = changes
            .iter()
            .map(|change| (change.path.as_str(), change))
            .collect();
        let numbers = number_code_groups(&self.groups);
        self.groups
            .iter()
            .zip(&numbers)
            .map(|(group, number)| ListedGroup {
                kind: group.kind,
                number: *number,
                title: title_of(group).into(),
                folder: group.folder.clone().into(),
                note: group.note.clone().map(SharedString::from),
                files: group
                    .paths
                    .iter()
                    .filter_map(|path| by_path.get(path.as_str()).copied().cloned())
                    .collect(),
            })
            .collect()
    }

    pub(super) fn list_easy_to_miss(&self) -> Vec<EasyToMiss> {
        let most_lines = self.settings.settings_lines_on_overview;
        let settings: HashSet<&String> = self
            .groups
            .iter()
            .filter(|group| group.kind == GroupKind::Settings)
            .flat_map(|group| &group.paths)
            .collect();
        self.easy_to_miss_paths
            .iter()
            .filter_map(|path| {
                let change = self.find_change(path)?;
                let lines = change.telling_lines(most_lines, &self.settings.comment_starts);
                Some(EasyToMiss {
                    path: path.clone().into(),
                    is_setting: settings.contains(&change.path),
                    hidden_lines: change.changed_lines().len() - lines.len(),
                    lines: lines
                        .into_iter()
                        .map(|line| line.to_owned().into())
                        .collect(),
                })
            })
            .collect()
    }

    /// Takes over new groups, and keeps showing the code the reader comments on or looks at if it still exists.
    pub(super) fn replace_groups(
        &mut self,
        grouped: GroupedChanges,
        commented: Option<SharedString>,
        cx: &mut App,
    ) {
        let before = std::mem::replace(&mut self.groups, grouped.grouping.groups);
        self.easy_to_miss_paths = grouped.grouping.easy_to_miss;
        self.missing = grouped.missing;
        self.moved = grouped.moved;
        if let Page::Group(shown) = &self.page {
            let paths = &before[shown.number].paths;
            let top = shown.diff.read(cx).top_visible_line(DiffSide::Modified);
            let seen = commented
                .into_iter()
                .chain(top.map(|line| line.path().clone()))
                .map(String::from)
                .filter(|path| paths.contains(path));
            let in_sight: Vec<String> = seen.chain(paths.iter().cloned()).collect();
            match self.find_group(&in_sight) {
                Some(number) => {
                    let diff = shown.diff.clone();
                    self.page = Page::Group(ShownGroup { number, diff });
                }
                None => self.page = Page::Overview,
            }
        }
        self.refresh_group(&HashSet::new(), cx);
        self.list_changes(cx);
    }

    /// Shows the files of the open group as they are now. A mark is about the latest code, so older code must not stay
    /// on screen.
    pub(super) fn refresh_group(&self, edited: &HashSet<String>, cx: &mut App) {
        if let Page::Group(shown) = &self.page {
            let files = self.files_of(&self.groups[shown.number]);
            self.replace_files(&shown.diff, files, edited, cx);
        }
    }

    fn files_of(&self, group: &Group) -> Vec<DiffFile> {
        let paths = group.paths.iter();
        paths
            .filter_map(|path| match self.shown_since_review(path) {
                Some(since) => Some(since.file.clone()),
                None => self.files.get(path).cloned(),
            })
            .collect()
    }

    /// Null when a group shows the whole change of the file.
    fn shown_since_review(&self, path: &str) -> Option<&SinceReview> {
        let since = self.since_review.get(path);
        since.filter(|_| !self.shown_whole.contains(path))
    }

    /// What is new since the review of a file, when the page shows only that.
    pub(super) fn since_review_on_page(&self, path: &str) -> Option<&FileChange> {
        if !matches!(self.page, Page::Group(_)) {
            return None;
        }
        self.shown_since_review(path).map(|since| &since.change)
    }

    /// The files on this page that show only what is new since their review.
    pub(super) fn files_since_review(&self) -> HashSet<SharedString> {
        let Page::Group(shown) = &self.page else {
            return HashSet::new();
        };
        let paths = self.groups[shown.number].paths.iter();
        paths
            .filter(|path| self.shown_since_review(path).is_some())
            .map(|path| path.clone().into())
            .collect()
    }

    /// The new line for an old one of a file that shows only what is new since its review.
    pub(super) fn new_line_since_review(&self, line: &DiffLinePosition) -> Option<usize> {
        self.since_review_on_page(line.path())?
            .closest_new_line_of(line.line())
    }

    /// The group with the first of these files that is still there.
    pub(super) fn find_group(&self, paths: &[String]) -> Option<usize> {
        paths.iter().find_map(|path| self.group_of(path))
    }
}

impl Review {
    pub(super) fn show_whole_change(&mut self, path: &str, is_whole: bool, cx: &mut Context<Self>) {
        let Content::Changes(live) = &mut self.content else {
            return;
        };
        if is_whole {
            live.shown_whole.insert(path.to_owned());
        } else {
            live.shown_whole.remove(path);
        }
        live.refresh_group(&HashSet::from([path.to_owned()]), cx);
        cx.notify();
    }

    pub(super) fn show_overview(&mut self, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        self.show_page(Page::Overview, cx);
    }

    pub(super) fn show_all_changes(&mut self, cx: &mut Context<Self>) {
        self.show_page(Page::AllChanges, cx);
    }

    pub(super) fn show_group(&mut self, number: usize, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        self.open_group(number, cx);
    }

    /// Without a place to come back to, for going back itself.
    pub(super) fn open_group(&mut self, number: usize, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        if matches!(&live.page, Page::Group(shown) if shown.number == number) {
            self.peek = None;
            cx.notify();
            return;
        }
        let Some(group) = live.groups.get(number) else {
            return;
        };
        let paths = group.paths.clone();
        let files = live.files_of(group);
        let settings = live.settings.clone();
        let diff = cx.new(|cx| new_diff(files, &settings, cx));
        Self::listen_to(&diff, cx);
        self.show_page(
            Page::Group(ShownGroup {
                number,
                diff: diff.clone(),
            }),
            cx,
        );
        if let Content::Changes(live) = &self.content {
            for change in paths.iter().filter_map(|path| live.find_change(path)) {
                live.fold(change, cx);
            }
            // Folding moves the view.
            scroll_to_top(&diff, cx);
        }
        self.wants_focus_on_code = true;
    }

    pub(super) fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        let Content::Changes(live) = &mut self.content else {
            return;
        };
        live.page = page;
        live.list_changes(cx);
        self.peek = None;
        self.link = None;
        self.hovered_links = None;
        self.current_change = None;
        self.finding_origin = None;
        self.pause_following(cx);
        cx.notify();
    }

    pub(super) fn show_file_in_group(&mut self, path: &str, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let Some(number) = live.group_of(path) else {
            return;
        };
        self.show_group(number, cx);
        if let Content::Changes(live) = &self.content
            && let Some(diff) = live.shown_diff()
        {
            diff.update(cx, |diff, cx| {
                diff.set_file_collapsed(path, false, cx);
                diff.scroll_to_file(path, cx);
            });
        }
    }

    pub(super) fn show_next_group(&mut self, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let next = match &live.page {
            Page::Group(shown) => shown.number + 1,
            Page::Overview | Page::AllChanges => 0,
        };
        if next < live.groups.len() {
            self.show_group(next, cx);
        }
    }

    /// Before the first group comes the overview.
    pub(super) fn show_previous_group(&mut self, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        match &live.page {
            Page::Overview => {}
            Page::Group(shown) if shown.number > 0 => self.show_group(shown.number - 1, cx),
            Page::Group(_) | Page::AllChanges => self.show_overview(cx),
        }
    }

    pub(super) fn toggle_group_reviewed(&mut self, number: usize, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let (Some(group), Some(listed)) = (live.groups.get(number), live.listed_groups.get(number))
        else {
            return;
        };
        let paths = group.paths.clone();
        let is_reviewed = listed.is_reviewed();
        self.set_reviewed(&paths, !is_reviewed, cx);
    }

    /// Marks the group on screen and goes to the next one that still needs a look, or else to the overview.
    pub(super) fn finish_group(&mut self, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let Page::Group(shown) = &live.page else {
            return;
        };
        let number = shown.number;
        let paths = live.groups[number].paths.clone();
        self.set_reviewed(&paths, true, cx);
        self.show_next_to_review(number, cx);
    }

    pub(super) fn show_next_to_review(&mut self, start: usize, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        match find_next_to_review(&live.listed_groups, start) {
            Some(next) => self.show_group(next, cx),
            None => self.show_overview(cx),
        }
    }
}

/// From `start` to the end and then from the first. Nobody has to read generated files.
fn find_next_to_review(groups: &[ListedGroup], start: usize) -> Option<usize> {
    let count = groups.len();
    (0..count)
        .map(|distance| (start + distance) % count)
        .find(|&number| {
            let group = &groups[number];
            group.kind != GroupKind::Generated && !group.is_reviewed()
        })
}

/// Counts from 1. Only code and arranged groups have an order to read it in, so the rest has no number.
fn number_code_groups(groups: &[Group]) -> Vec<Option<usize>> {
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

fn title_of(group: &Group) -> String {
    match group.kind {
        GroupKind::Settings => t!("group.settings").to_string(),
        GroupKind::Code | GroupKind::Arranged => {
            let names = group.names.join(", ");
            match group.unnamed_files {
                0 => names,
                count => t!("group.names_and_more", names = names, count = count).to_string(),
            }
        }
        GroupKind::OtherTests => t!("group.other_tests").to_string(),
        GroupKind::Docs => t!("group.docs").to_string(),
        GroupKind::Translations => t!("group.translations").to_string(),
        GroupKind::RepeatedEdit => t!("group.repeated_edit").to_string(),
        GroupKind::NoCode => t!("group.no_code").to_string(),
        GroupKind::Generated => t!("group.generated").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use offleash_core::reviewed::ReviewState;

    use super::*;

    #[test]
    fn finishing_goes_on_to_what_still_needs_a_look() {
        let groups = [
            listed(GroupKind::Settings, ReviewState::ToReview),
            listed(GroupKind::Code, ReviewState::Reviewed),
            listed(GroupKind::Code, ReviewState::ChangedSince),
            listed(GroupKind::Generated, ReviewState::ToReview),
        ];

        assert_eq!(find_next_to_review(&groups, 1), Some(2));
        assert_eq!(find_next_to_review(&groups, 3), Some(0));
        assert_eq!(find_next_to_review(&groups[3..], 0), None);
        assert_eq!(find_next_to_review(&[], 0), None);
    }

    fn listed(kind: GroupKind, state: ReviewState) -> ListedGroup {
        ListedGroup {
            kind,
            number: None,
            title: "".into(),
            folder: "".into(),
            note: None,
            files: vec![ListedChange {
                path: "a".into(),
                added: 1,
                removed: 0,
                state,
                is_generated: false,
            }],
        }
    }
}
