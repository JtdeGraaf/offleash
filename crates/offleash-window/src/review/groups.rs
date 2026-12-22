use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::diff::{DiffSide, DiffState};
use gpui_kit::{App, AppContext as _, Context, Entity, SharedString};
use offleash_core::groups::{Group, GroupKind};
use rust_i18n::t;

use crate::peek::Peek;
use crate::review::live::{LiveChanges, new_diff, scroll_to_top};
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

/// A settings file with what changed in it, shown on the overview because it is easy to miss.
pub(super) struct SettingsChange {
    pub(super) path: SharedString,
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
                files: group
                    .paths
                    .iter()
                    .filter_map(|path| by_path.get(path.as_str()).copied().cloned())
                    .collect(),
                uses: group
                    .uses
                    .iter()
                    .filter_map(|used| Some((numbers[used.group]?, used.names.join(", ").into())))
                    .collect(),
            })
            .collect()
    }

    pub(super) fn find_settings_changes(&self) -> Vec<SettingsChange> {
        let most_lines = self.settings.settings_lines_on_overview;
        self.groups
            .iter()
            .filter(|group| group.kind == GroupKind::Settings)
            .flat_map(|group| &group.paths)
            .filter_map(|path| {
                let lines = self.find_change(path)?.changed_lines();
                Some(SettingsChange {
                    path: path.clone().into(),
                    hidden_lines: lines.len().saturating_sub(most_lines),
                    lines: lines
                        .into_iter()
                        .take(most_lines)
                        .map(|line| line.to_owned().into())
                        .collect(),
                })
            })
            .collect()
    }

    /// Takes over the groups after an edit, and keeps showing the same code if it still exists.
    pub(super) fn replace_groups(
        &mut self,
        groups: Vec<Group>,
        edited: &HashSet<String>,
        cx: &mut Context<Review>,
    ) {
        let before = std::mem::replace(&mut self.groups, groups);
        if let Page::Group(shown) = &self.page {
            let paths_before = &before[shown.number].paths;
            // The first of its files that is still there tells which group it is now.
            let number = paths_before.iter().find_map(|path| self.group_of(path));
            match number {
                Some(number) => self.follow_group(number, paths_before, edited, cx),
                None => self.page = Page::Overview,
            }
        }
        self.list_changes(cx);
    }

    fn follow_group(
        &mut self,
        number: usize,
        paths_before: &[String],
        edited: &HashSet<String>,
        cx: &mut Context<Review>,
    ) {
        let Page::Group(shown) = &mut self.page else {
            return;
        };
        shown.number = number;
        let diff = shown.diff.clone();
        let paths = &self.groups[number].paths;
        if paths == paths_before && !paths.iter().any(|path| edited.contains(path)) {
            return;
        }
        let files: Vec<_> = paths
            .iter()
            .filter_map(|path| self.files.get(path).cloned())
            .collect();
        let place = diff.read(cx).top_visible_line(DiffSide::Modified);
        diff.update(cx, |diff, cx| diff.set_files(files, cx));
        for path in paths {
            let is_new = !paths_before.contains(path);
            if let Some(change) = self.find_change(path)
                && (is_new || edited.contains(path) && !change.is_generated)
            {
                self.fold(change, cx);
            }
        }
        // Folding moves the view, so this comes last.
        diff.update(cx, |diff, cx| {
            if let Some(place) = place
                && !diff.is_file_collapsed(place.path())
            {
                diff.scroll_to_line(place, cx);
            }
        });
    }
}

impl Review {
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
        let files = paths
            .iter()
            .filter_map(|path| live.files.get(path).cloned())
            .collect();
        let settings = live.settings.clone();
        let diff = cx.new(|cx| new_diff(files, &settings, cx));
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
    }

    pub(super) fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        let Content::Changes(live) = &mut self.content else {
            return;
        };
        live.page = page;
        live.list_changes(cx);
        self.peek = None;
        self.link = None;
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

/// Counts from 1. Only code has an order to read it in, so the rest has no number.
fn number_code_groups(groups: &[Group]) -> Vec<Option<usize>> {
    let mut count = 0;
    groups
        .iter()
        .map(|group| {
            let is_code = group.kind == GroupKind::Code;
            count += usize::from(is_code);
            is_code.then_some(count)
        })
        .collect()
}

fn title_of(group: &Group) -> String {
    match group.kind {
        GroupKind::Settings => t!("group.settings").to_string(),
        GroupKind::Code => {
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
            files: vec![ListedChange {
                path: "a".into(),
                added: 1,
                removed: 0,
                state,
                is_generated: false,
            }],
            uses: Vec::new(),
        }
    }
}
