use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::diff::{DiffFile, DiffLinePosition, DiffSide, DiffState};
use gpui_kit::{App, AppContext as _, Context, Entity, SharedString, Window};
use offleash_core::changes::FileChange;
use offleash_core::groups::{Group, GroupKind, number_groups};
use offleash_core::look::GroupedChanges;
use offleash_core::reviewed::ReviewState;
use rust_i18n::t;

use crate::jump::Step;
use crate::peek::Peek;
use crate::review::live::{LiveChanges, OnlyNew, new_diff, scroll_to_top};
use crate::review::loaded::LoadedReview;
use crate::side_panel::{GroupInList, ListedChange, ListedGroup, ListedPage, PanelEvent};

/// What the main part of the review shows.
pub(super) enum Page {
    /// All that is on the pull request, and nothing of the user.
    PullRequest,
    /// Where to start: the settings that changed, and all groups.
    Overview,
    /// How the web app looks, before and now.
    WebPages,
    Group(ShownGroup),
    AllChanges,
    /// Only what is new since the user sent comments.
    SinceComments(Entity<DiffState>),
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
            Self::PullRequest => ListedPage::PullRequest,
            Self::Overview => ListedPage::Overview,
            Self::WebPages => ListedPage::WebPages,
            Self::Group(shown) => ListedPage::Group(shown.number),
            Self::AllChanges => ListedPage::AllChanges,
            Self::SinceComments(_) => ListedPage::SinceComments,
        }
    }
}

impl LiveChanges {
    /// Null on the overview.
    pub(super) fn shown_diff(&self) -> Option<&Entity<DiffState>> {
        match &self.page {
            Page::PullRequest | Page::Overview | Page::WebPages => None,
            Page::Group(shown) => Some(&shown.diff),
            Page::AllChanges => Some(&self.diff),
            Page::SinceComments(diff) => Some(diff),
        }
    }

    pub(super) fn diffs(&self) -> impl Iterator<Item = &Entity<DiffState>> {
        let own = match &self.page {
            Page::Group(shown) => Some(&shown.diff),
            Page::SinceComments(diff) => Some(diff),
            Page::PullRequest | Page::Overview | Page::WebPages | Page::AllChanges => None,
        };
        [&self.diff].into_iter().chain(own)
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
        let numbers = number_groups(&self.groups);
        self.groups
            .iter()
            .zip(&numbers)
            .map(|(group, number)| ListedGroup {
                kind: group.kind,
                number: *number,
                title: title_of(group).into(),
                folder: group.folder.clone().into(),
                note: group
                    .note
                    .as_ref()
                    .map(|note| self.link_names(note, &group.paths)),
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
        self.outline = grouped.outline;
        self.count_change();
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
        self.refresh_own_page(&HashSet::new(), cx);
        self.list_changes(cx);
    }

    /// Shows the files of a page of its own as they are now. A mark is about the latest code, so older code must not
    /// stay on screen.
    pub(super) fn refresh_own_page(&self, edited: &HashSet<String>, cx: &mut App) {
        if let Page::Group(shown) = &self.page {
            let files = self.files_of(&self.groups[shown.number]);
            self.replace_files(&shown.diff, files, edited, cx);
        }
        if let Page::SinceComments(diff) = &self.page {
            self.replace_files(diff, self.files_since_comments(), edited, cx);
        }
    }

    pub(super) fn files_of(&self, group: &Group) -> Vec<DiffFile> {
        let paths = group.paths.iter();
        paths
            .filter_map(|path| match self.shown_since_review(path) {
                Some(since) => Some(since.file.clone()),
                None => self.find_shown_file(path).cloned(),
            })
            .collect()
    }

    /// Null when a group shows the whole change of the file.
    fn shown_since_review(&self, path: &str) -> Option<&OnlyNew> {
        let since = self.since_review.get(path);
        since.filter(|_| !self.shown_whole.contains(path))
    }

    /// What is new in a file since its review or since the comments, when the page shows only that.
    pub(super) fn only_new_on_page(&self, path: &str) -> Option<&FileChange> {
        match self.page {
            Page::PullRequest | Page::Overview | Page::WebPages | Page::AllChanges => None,
            Page::Group(_) => self.shown_since_review(path).map(|since| &since.change),
            Page::SinceComments(_) => self.change_since_comments(path),
        }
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

    /// Where something about this line belongs on the page. Null when the file shows other old lines than those of the
    /// base.
    pub(super) fn place_on_page(&self, line: &DiffLinePosition) -> Option<DiffLinePosition> {
        let is_old = line.side() == DiffSide::Original;
        if is_old && self.only_new_on_page(line.path()).is_some() {
            return None;
        }
        Some(self.as_shown_line(line))
    }

    /// The new line for an old one of a file that shows only what is new.
    pub(super) fn new_line_of_only_new(&self, line: &DiffLinePosition) -> Option<usize> {
        self.only_new_on_page(line.path())?
            .closest_new_line_of(line.line())
    }

    /// The group with the first of these files that is still there.
    pub(super) fn find_group(&self, paths: &[String]) -> Option<usize> {
        paths.iter().find_map(|path| self.group_of(path))
    }
}

impl LoadedReview {
    pub(super) fn show_whole_change(&mut self, path: &str, is_whole: bool, cx: &mut Context<Self>) {
        let live = &mut self.live;
        if is_whole {
            live.shown_whole.insert(path.to_owned());
        } else {
            live.shown_whole.remove(path);
        }
        live.count_change();
        live.refresh_own_page(&HashSet::from([path.to_owned()]), cx);
        cx.notify();
    }

    pub(super) fn show_overview(&mut self, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        self.show_page(Page::Overview, cx);
    }

    pub(super) fn show_pull_request(&mut self, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        self.show_page(Page::PullRequest, cx);
    }

    /// As the user left them.
    pub(super) fn show_web_pages(&mut self, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        self.show_page(Page::WebPages, cx);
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
        let live = &self.live;
        if matches!(&live.page, Page::Group(shown) if shown.number == number) {
            self.large = None;
            self.close_peek();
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
        let live = &self.live;
        live.fold(paths.iter().filter_map(|path| live.find_change(path)), cx);
        // Folding moves the view.
        scroll_to_top(&diff, cx);
        self.tell_file(paths.first().map(String::as_str), cx);
    }

    /// The list marks the file the reader is at.
    pub(super) fn tell_file(&self, path: Option<&str>, cx: &mut Context<Self>) {
        let file = path.map(|path| SharedString::from(path.to_owned()));
        let listed = &self.live.listed;
        listed.update(cx, |listed, cx| listed.show_file(file, cx));
    }

    pub(super) fn tell_file_at_top(&self, cx: &mut Context<Self>) {
        let Some(diff) = self.live.shown_diff() else {
            return;
        };
        let top = diff.read(cx).top_visible_line(DiffSide::Modified);
        // Null for a moment after the code changed.
        if let Some(top) = top {
            self.tell_file(Some(top.path()), cx);
        }
    }

    pub(super) fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.large = None;
        self.leave_since_comments();
        let live = &mut self.live;
        live.page = page;
        live.list_changes(cx);
        self.tell_file(None, cx);
        self.close_peek();
        self.link = None;
        self.hovered_links = None;
        self.current_change = None;
        self.made_room = None;
        self.pause_following(cx);
        // The code that had the keys can be gone.
        self.wants_focus_on_code = true;
        cx.notify();
    }

    pub(super) fn show_file_in_group(&mut self, path: &str, cx: &mut Context<Self>) {
        let live = &self.live;
        let Some(number) = live.group_of(path) else {
            return;
        };
        self.show_group(number, cx);
        if let Some(diff) = self.live.shown_diff() {
            diff.update(cx, |diff, cx| {
                diff.set_file_collapsed(path, false, cx);
                diff.scroll_to_file(path, cx);
            });
            self.tell_file(Some(path), cx);
        }
    }

    fn number_on_screen(&self) -> Option<usize> {
        match &self.live.page {
            Page::Group(shown) => Some(shown.number),
            Page::PullRequest
            | Page::Overview
            | Page::WebPages
            | Page::AllChanges
            | Page::SinceComments(_) => None,
        }
    }

    /// Of this review, or of another one that is together with it.
    fn go_to_group(&mut self, to: GroupInList, cx: &mut Context<Self>) {
        if to.listed == self.live.listed {
            self.show_group(to.group, cx);
            return;
        }
        let event = PanelEvent::GroupChosen(to.group);
        to.listed.update(cx, |_, cx| cx.emit(event));
    }

    pub(super) fn show_next_group(&mut self, cx: &mut Context<Self>) {
        let (panel, shown) = (self.side_panel.read(cx), self.number_on_screen());
        if let Some(next) = panel.next_group(&self.live.listed, shown, cx) {
            self.go_to_group(next, cx);
        }
    }

    /// Before the first group comes the overview.
    pub(super) fn show_previous_group(&mut self, cx: &mut Context<Self>) {
        let shown = self.number_on_screen();
        let panel = self.side_panel.read(cx);
        let previous = shown.and_then(|shown| panel.previous_group(&self.live.listed, shown, cx));
        match previous {
            Some(previous) => self.go_to_group(previous, cx),
            None if matches!(self.live.page, Page::PullRequest | Page::Overview) => {}
            None => self.show_overview(cx),
        }
    }

    pub(super) fn toggle_group_reviewed(
        &mut self,
        number: usize,
        click: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let live = &self.live;
        let (Some(group), Some(listed)) = (live.groups.get(number), live.listed_groups.get(number))
        else {
            return;
        };
        let paths = group.paths.clone();
        let is_reviewed = listed.is_reviewed();
        self.set_reviewed(&paths, !is_reviewed, click, cx);
    }

    /// Marks the group on screen and goes to the next one that still needs a look, or else to the overview.
    pub(super) fn finish_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live = &self.live;
        // That page has no groups, so it goes by file.
        if matches!(live.page, Page::SinceComments(_)) {
            self.finish_file(window, cx);
            return;
        }
        let Page::Group(shown) = &live.page else {
            return;
        };
        let number = shown.number;
        let paths = live.groups[number].paths.clone();
        self.finish(&paths, cx);
        self.show_next_to_review(Some(number), cx);
    }

    /// Goes on with the next change, and after the last file of a group with the next group.
    pub(super) fn finish_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live = &self.live;
        let Some(diff) = live.shown_diff().map(|diff| diff.read(cx)) else {
            return;
        };
        let Some(line) = self.shown_line(diff) else {
            return;
        };
        let path = line.path().to_string();
        if live.find_change(&path).is_none() {
            return;
        }
        if live.hides_unseen_code(&path) {
            self.show_unseen_code(&path, cx);
            return;
        }
        self.finish(&[path], cx);
        let live = &self.live;
        let finished = match &live.page {
            Page::Group(shown) if live.listed_groups[shown.number].is_reviewed() => {
                Some(shown.number)
            }
            _ => None,
        };
        match finished {
            Some(number) => self.show_next_to_review(Some(number), cx),
            None => self.step(Step::Next, window, cx),
        }
    }

    fn finish(&mut self, paths: &[String], cx: &mut Context<Self>) {
        let live = &self.live;
        let is_new = |path: &&String| {
            let change = live.find_change(path);
            change.is_some_and(|change| live.reviewed.state_of(change) != ReviewState::Reviewed)
        };
        let new: Vec<String> = paths.iter().filter(is_new).cloned().collect();
        if !new.is_empty() {
            self.set_reviewed(&new, true, None, cx);
        }
    }

    /// Goes back to the files that were marked last, without their marks. Also when that was in another review of the list.
    pub(super) fn undo_finish(&mut self, cx: &mut Context<Self>) {
        self.side_panel
            .update(cx, |panel, cx| panel.undo_marked(cx));
    }

    pub(super) fn undo_own_finish(&mut self, shows_files: bool, cx: &mut Context<Self>) {
        let Some(earlier) = self.finished.take() else {
            return;
        };
        let paths: Vec<String> = earlier.paths().map(str::to_owned).collect();
        let before_undo = self.live.reviewed.put_back(earlier.clone());
        self.save_marks(
            &paths,
            before_undo,
            move |store| store.put_back(&earlier),
            cx,
        );
        if let Some(first) = paths.first().filter(|_| shows_files) {
            self.show_file_in_group(first, cx);
        }
    }

    /// Goes on after the last group that is reviewed, so not back to one that was left for later.
    pub(super) fn continue_reviewing(&mut self, cx: &mut Context<Self>) {
        self.show_next_to_review(None, cx);
    }

    fn show_next_to_review(&mut self, finished: Option<usize>, cx: &mut Context<Self>) {
        let panel = self.side_panel.read(cx);
        match panel.next_to_review(&self.live.listed, finished, cx) {
            Some(next) => self.go_to_group(next, cx),
            None => self.show_overview(cx),
        }
    }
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
        GroupKind::Assets => t!("group.assets").to_string(),
        GroupKind::Docs => t!("group.docs").to_string(),
        GroupKind::Translations => t!("group.translations").to_string(),
        GroupKind::RepeatedEdit => t!("group.repeated_edit").to_string(),
        GroupKind::NoCode => t!("group.no_code").to_string(),
        GroupKind::Generated => t!("group.generated").to_string(),
    }
}
