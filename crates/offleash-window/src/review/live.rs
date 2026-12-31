use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use async_channel::{Receiver, unbounded};
use gpui_kit::component::diff::{
    DiffFile, DiffFileStatus, DiffLinePosition, DiffMode, DiffParseError, DiffSide, DiffState,
};
use gpui_kit::{App, Context, Entity, SharedString, Window, px};
use offleash_core::arrangement::ArrangedGroup;
use offleash_core::changes::{ChangeWithoutSpaces, Changes, Edit, FileChange};
use offleash_core::comments::WorktreeKey;
use offleash_core::commits::CommitTitles;
use offleash_core::companions::MissingFile;
use offleash_core::groups::Group;
use offleash_core::inbox::Worktree;
use offleash_core::index::Index;
use offleash_core::look::{
    Comparison, FirstLook, LatestCode, LatestLook, LookError, ReadChanges, ReadReview, Source,
    look_first,
};
use offleash_core::moved::MovedCode;
use offleash_core::named_places::LinkedText;
use offleash_core::outline::Declaration;
use offleash_core::previews::{has_picture, has_preview};
use offleash_core::rendering::find_renderer;
use offleash_core::reviewed::{Progress, ReviewState, ReviewedFiles};
use offleash_core::settings::Settings;
use offleash_core::summary::Summary;
use offleash_core::watch::WatchEvent;
use rust_i18n::t;
use thiserror::Error;

use crate::comments::follow_line;
use crate::error_text::ErrorText;
use crate::review::groups::{EasyToMiss, Page};
use crate::review::since_comments::SinceComments;
use crate::side_panel::{ListedChange, ListedGroup, ListedReview};

/// The changes on screen, and everything known about them.
pub(super) struct LiveChanges {
    pub(super) source: Source,
    /// Shared with the work in the background.
    pub(super) index: Arc<Index>,
    pub(super) changes: Changes,
    /// Every changed file as the diff shows it, by path.
    pub(super) files: HashMap<String, DiffFile>,
    /// All changes at once.
    pub(super) diff: Entity<DiffState>,
    /// The same changes in the order to review them. For a moment after an edit they are from before it.
    pub(super) groups: Vec<Group>,
    pub(super) listed_groups: Rc<[ListedGroup]>,
    pub(super) worktree: WorktreeKey,
    /// What an AI tool arranged, also while our own groups are shown.
    pub(super) arranged: Vec<ArrangedGroup>,
    pub(super) shows_own_groups: bool,
    /// Null when no AI tool wrote one.
    pub(super) summary: Option<Summary>,
    pub(super) summary_text: LinkedText,
    pub(super) commits: CommitTitles,
    pub(super) easy_to_miss_paths: Vec<String>,
    /// Files that usually change along with one that did.
    pub(super) missing: Vec<MissingFile>,
    pub(super) moved: Vec<MovedCode>,
    /// The types and methods that are new, changed or gone, by path.
    pub(super) outline: HashMap<String, Vec<Declaration>>,
    pub(super) easy_to_miss: Vec<EasyToMiss>,
    /// The files that git could not merge by itself.
    pub(super) conflicts: Vec<String>,
    pub(super) page: Page,
    /// What the list beside the review shows of it.
    pub(super) listed: Entity<ListedReview>,
    pub(super) reviewed: ReviewedFiles,
    /// The files that need no more attention, for the marks above them.
    pub(super) reviewed_paths: Rc<HashSet<String>>,
    /// The files that show more than their lines, such as pictures.
    pub(super) previewed_paths: HashSet<String>,
    /// Files that changed again after their review, with only what is new.
    pub(super) since_review: HashMap<String, OnlyNew>,
    pub(super) since_comments: SinceComments,
    /// Files with lines that changed only in spaces, without those. Empty while the reader wants to see them.
    pub(super) without_spaces: HashMap<String, WithoutSpaces>,
    /// The files since their review that the reader wants to see whole.
    pub(super) shown_whole: HashSet<String>,
    pub(super) latest_edit: Option<DiffLinePosition>,
    /// Higher after every change of what is on the pages.
    pub(super) code_version: Cell<usize>,
    pub(super) settings: Settings,
}

/// A file with only what is new since a certain moment. Its old lines are from then, not from the base.
pub(super) struct OnlyNew {
    pub(super) change: FileChange,
    pub(super) file: DiffFile,
}

impl OnlyNew {
    /// Null when it can't be shown.
    pub(super) fn read(change: FileChange, hides_spaces: bool) -> Option<Self> {
        let without = hides_spaces.then(|| change.without_spaces()).flatten();
        let change = without.map_or(change, |without| without.change);
        let file = read_diff_file(&change).ok()?;
        Some(Self { change, file })
    }
}

/// A file in which lines with only other spaces are shown as unchanged.
pub(super) struct WithoutSpaces {
    change: FileChange,
    file: DiffFile,
    /// For each old line that is no longer shown as removed, the new line that has its code.
    new_lines: HashMap<usize, usize>,
}

/// What there is to show when a review opens.
pub(super) enum Opening {
    Read(
        Box<ReadReview>,
        HashMap<String, DiffFile>,
        Receiver<WatchEvent>,
    ),
    /// Another branch is checked out by now. This is what the worktree is.
    Moved(Box<Worktree>),
}

#[derive(Debug, Error)]
pub(super) enum ReviewError {
    #[error(transparent)]
    Look(#[from] LookError),
    #[error(transparent)]
    NotUnderstood(#[from] DiffParseError),
}

impl ErrorText for ReviewError {
    fn text(&self) -> String {
        match self {
            Self::Look(error) => error.text(),
            Self::NotUnderstood(error) => t!(
                "error.changes_not_understood",
                line = error.line(),
                reason = error.message()
            )
            .to_string(),
        }
    }
}

impl LiveChanges {
    pub(super) fn new(
        read: ReadChanges,
        files: HashMap<String, DiffFile>,
        diff: Entity<DiffState>,
        listed: Entity<ListedReview>,
    ) -> Self {
        Self {
            source: read.source,
            index: Arc::new(read.index),
            changes: read.changes,
            files,
            diff,
            groups: read.grouped.grouping.groups,
            listed_groups: Rc::new([]),
            worktree: read.worktree,
            arranged: read.arranged,
            shows_own_groups: false,
            summary: read.summary,
            summary_text: LinkedText::default(),
            commits: read.commits,
            easy_to_miss_paths: read.grouped.grouping.easy_to_miss,
            missing: read.grouped.missing,
            moved: read.grouped.moved,
            outline: read.grouped.outline,
            easy_to_miss: Vec::new(),
            conflicts: Vec::new(),
            page: Page::Overview,
            listed,
            reviewed: read.reviewed,
            reviewed_paths: Rc::default(),
            previewed_paths: HashSet::new(),
            since_review: HashMap::new(),
            since_comments: SinceComments::new(read.commented),
            without_spaces: HashMap::new(),
            shown_whole: HashSet::new(),
            latest_edit: None,
            code_version: Cell::default(),
            settings: read.settings,
        }
    }

    pub(super) fn show_first(&mut self, cx: &mut App) {
        self.find_without_spaces();
        self.find_since_review();
        self.find_since_comments();
        if self.settings.hide_spaces {
            self.refresh_diffs(cx);
        }
        self.fold(self.changes.files().iter(), cx);
        self.list_changes(cx);
        // Folding moves the view.
        scroll_to_top(&self.diff, cx);
    }

    /// For the side panel and long names.
    pub(super) fn has_room(&self, window: &Window) -> bool {
        window.viewport_size().width >= px(self.settings.side_panel_from_width as f32)
    }

    /// Folds what doesn't need attention, and unfolds what does again.
    pub(super) fn fold<'a>(
        &self,
        changes: impl Iterator<Item = &'a FileChange> + Clone,
        cx: &mut App,
    ) {
        for diff in self.diffs() {
            self.fold_in(diff, changes.clone(), cx);
        }
    }

    /// Shows the files after an edit, with the same code in sight.
    pub(super) fn replace_files(
        &self,
        diff: &Entity<DiffState>,
        files: Vec<DiffFile>,
        edited: &HashSet<String>,
        cx: &mut App,
    ) {
        let before = diff.read(cx).files().to_vec();
        let paths_before: HashSet<&str> = before.iter().map(|file| file.path().as_str()).collect();
        let is_new = |path: &str| !paths_before.contains(path);
        let has_changed = files.len() != before.len()
            || files.iter().zip(&before).any(|(now, before)| {
                now.path() != before.path() || edited.contains(now.path().as_str())
            });
        if !has_changed {
            return;
        }
        // A generated file the reader unfolded stays that way.
        let needs_folding = |change: &FileChange| {
            is_new(&change.path) || (edited.contains(&change.path) && !change.is_generated)
        };
        self.show_files(diff, files, needs_folding, cx);
    }

    /// Shows everything again after the reader chose another way to look, with the same code in sight.
    pub(super) fn refresh_diffs(&self, cx: &mut App) {
        self.show_files(&self.diff, self.shown_files(), |_| false, cx);
        if let Page::Group(shown) = &self.page {
            let files = self.files_of(&self.groups[shown.number]);
            self.show_files(&shown.diff, files, |_| false, cx);
        }
        if let Page::SinceComments(diff) = &self.page {
            self.show_files(diff, self.files_since_comments(), |_| false, cx);
        }
    }

    fn show_files(
        &self,
        diff: &Entity<DiffState>,
        files: Vec<DiffFile>,
        needs_folding: impl Fn(&FileChange) -> bool,
        cx: &mut App,
    ) {
        let before = diff.read(cx).files().to_vec();
        self.count_change();
        let top = diff.read(cx).top_visible_line(DiffSide::Modified);
        let top = top.and_then(|top| follow_line(&top, &before, &files));
        diff.update(cx, |diff, cx| diff.set_files(files.clone(), cx));
        let changes = files
            .iter()
            .filter_map(|file| self.find_change(file.path()));
        self.fold_in(diff, changes.filter(|change| needs_folding(change)), cx);
        // Folding moves the view, so this comes last.
        diff.update(cx, |diff, cx| {
            if let Some(top) = top
                && !diff.is_file_collapsed(top.path())
            {
                diff.scroll_to_line(top, cx);
            }
        });
    }

    /// Something else is on the pages now.
    pub(super) fn count_change(&self) {
        self.code_version.set(self.code_version.get() + 1);
    }

    /// All at once, because every call lays out the whole page again.
    fn fold_in<'a>(
        &self,
        diff: &Entity<DiffState>,
        changes: impl Iterator<Item = &'a FileChange>,
        cx: &mut App,
    ) {
        let (folded, unfolded): (Vec<&FileChange>, Vec<_>) = changes.partition(|change| {
            change.is_generated || self.reviewed.state_of(change) == ReviewState::Reviewed
        });
        let paths_of = |changes: Vec<&FileChange>| -> Vec<SharedString> {
            let paths = changes.into_iter().map(|change| change.path.clone().into());
            paths.collect()
        };
        diff.update(cx, |diff, cx| {
            diff.set_files_collapsed(paths_of(folded), true, cx);
            diff.set_files_collapsed(paths_of(unfolded), false, cx);
        });
    }

    pub(super) fn find_change(&self, path: &str) -> Option<&FileChange> {
        self.changes
            .files()
            .iter()
            .find(|change| change.path == path)
    }

    /// As the reader sees it when the whole change is shown.
    pub(super) fn find_shown_change(&self, path: &str) -> Option<&FileChange> {
        match self.without_spaces.get(path) {
            Some(without) => Some(&without.change),
            None => self.find_change(path),
        }
    }

    pub(super) fn find_shown_file(&self, path: &str) -> Option<&DiffFile> {
        match self.without_spaces.get(path) {
            Some(without) => Some(&without.file),
            None => self.files.get(path),
        }
    }

    pub(super) fn has_picture(&self, path: &str) -> bool {
        has_picture(path, &self.settings.previews)
    }

    /// All files, in the order of the changes.
    pub(super) fn shown_files(&self) -> Vec<DiffFile> {
        let changes = self.changes.files().iter();
        changes
            .filter_map(|change| self.find_shown_file(&change.path).cloned())
            .collect()
    }

    /// The new line in place of an old one that is not shown as removed, because only its spaces changed.
    pub(super) fn as_shown_line(&self, line: &DiffLinePosition) -> DiffLinePosition {
        let without = self.without_spaces.get(line.path().as_str());
        let new_line = without
            .filter(|_| line.side() == DiffSide::Original)
            .and_then(|without| without.new_lines.get(&line.line()));
        match new_line {
            Some(&new_line) => {
                DiffLinePosition::new(line.path().clone(), DiffSide::Modified, new_line)
            }
            None => line.clone(),
        }
    }

    /// The line of the newest edit. One in a generated file is nothing to jump to.
    pub(super) fn find_edit_to_jump_to(&self, edits: &[Edit]) -> Option<DiffLinePosition> {
        edits.iter().find_map(|edit| {
            let change = self.find_change(&edit.path);
            if change.is_some_and(|change| change.is_generated) {
                return None;
            }
            let path = edit.path.clone();
            Some(DiffLinePosition::new(path, DiffSide::Modified, edit.line?))
        })
    }

    pub(super) fn find_without_spaces(&mut self) {
        self.without_spaces.clear();
        if !self.settings.hide_spaces {
            return;
        }
        let changes = self.changes.files().iter();
        let without_spaces = changes.filter_map(|change| {
            let ChangeWithoutSpaces { change, new_lines } = change.without_spaces()?;
            let without = WithoutSpaces {
                // If it can't be shown, the whole change is.
                file: read_diff_file(&change).ok()?,
                change,
                new_lines,
            };
            Some((without.change.path.clone(), without))
        });
        self.without_spaces = without_spaces.collect();
    }

    pub(super) fn find_since_review(&mut self) {
        self.count_change();
        let lines_around = self.settings.hidden_lines_around_change;
        let hides_spaces = self.settings.hide_spaces;
        self.since_review = self
            .changes
            .files()
            .iter()
            .filter_map(|change| {
                let change = self.reviewed.since_review(change, lines_around)?;
                // If it can't be shown, the whole change is.
                let new = OnlyNew::read(change, hides_spaces)?;
                Some((new.change.path.clone(), new))
            })
            .collect();
    }

    pub(super) fn list_changes(&mut self, cx: &mut App) {
        let listed: Vec<ListedChange> = self
            .changes
            .files()
            .iter()
            .map(|change| {
                let file = self.find_shown_file(&change.path);
                let shown = self.find_shown_change(&change.path);
                let has_lines = shown.is_some_and(|shown| !shown.change_starts().is_empty());
                ListedChange {
                    path: change.path.clone().into(),
                    added: file.map_or(0, DiffFile::additions),
                    removed: file.map_or(0, DiffFile::deletions),
                    state: self.reviewed.state_of(change),
                    is_generated: change.is_generated,
                    status: file.map_or(DiffFileStatus::Modified, DiffFile::status),
                    has_stop: has_lines || self.previewed_paths.contains(&change.path),
                }
            })
            .collect();
        let reviewed_paths = listed
            .iter()
            .filter(|change| change.state == ReviewState::Reviewed)
            .map(|change| change.path.to_string());
        self.reviewed_paths = Rc::new(reviewed_paths.collect());
        let changes = self.changes.files().iter();
        let previewed = changes.filter(|change| {
            has_preview(change, &self.settings.previews)
                || find_renderer(&change.path, &self.settings.rendering).is_some()
        });
        self.previewed_paths = previewed.map(|change| change.path.clone()).collect();
        self.listed_groups = self.list_groups(&listed);
        self.easy_to_miss = self.list_easy_to_miss();
        self.link_summary();
        let files = self.changes.files().iter();
        let conflicts = files.filter(|change| change.has_conflict());
        self.conflicts = conflicts.map(|change| change.path.clone()).collect();
        let (groups, page) = (self.listed_groups.clone(), self.page.listed());
        self.listed.update(cx, |list, cx| {
            list.show_changes(listed, cx);
            list.show_groups(groups, page, cx);
        });
    }

    /// Null when git is not halfway a merge or a rebase.
    pub(super) fn tell_conflicts(&self) -> Option<SharedString> {
        let paths: Vec<&str> = self.conflicts.iter().map(String::as_str).collect();
        let text = t!("review.conflicts", paths = paths.join(", "));
        (!paths.is_empty()).then(|| text.to_string().into())
    }

    pub(super) fn link_summary(&mut self) {
        let text = self.summary.as_ref().map(|summary| summary.text.as_str());
        self.summary_text = self.link_names(text.unwrap_or_default(), &[]);
    }

    pub(super) fn progress(&self) -> Progress {
        let changes = self.changes.files().iter();
        let to_review = || changes.clone().filter(|change| !change.is_generated);
        let is_reviewed = |change: &&FileChange| self.reviewed_paths.contains(&change.path);
        Progress {
            reviewed: to_review().filter(is_reviewed).count(),
            files: to_review().count(),
        }
    }

    pub(super) fn take_over(&mut self, latest: LatestLook) -> Result<Vec<Edit>, ReviewError> {
        // First what can fail, so an error leaves everything as it was.
        let mut files = HashMap::new();
        for change in &latest.changes {
            let is_same = |known: &&FileChange| known.patch == change.patch;
            let known = self
                .find_change(&change.path)
                .filter(is_same)
                .and_then(|known| self.files.get(&known.path));
            let file = match known {
                Some(file) => file.clone(),
                None => read_diff_file(change)?,
            };
            files.insert(change.path.clone(), file);
        }
        match latest.code {
            LatestCode::Changed(update) => Arc::make_mut(&mut self.index).take_over(update),
            LatestCode::All(index) => self.index = Arc::new(index),
        }
        self.files = files;
        self.commits = latest.commits;
        let edits = self.changes.update(latest.changes, SystemTime::now());
        self.find_without_spaces();
        self.find_since_review();
        self.find_since_comments();
        Ok(edits)
    }
}

pub(super) fn read_first(
    data_folder: Arc<Path>,
    comparison: &Comparison,
) -> Result<Opening, ReviewError> {
    let (sender, events) = unbounded();
    let first_look = look_first(data_folder, comparison, move |event| {
        // Nobody listens any more once the review is closed.
        let _ = sender.try_send(event);
    })?;
    match first_look {
        FirstLook::Moved(worktree) => Ok(Opening::Moved(worktree)),
        FirstLook::Read(read) => {
            let files = read_diff_files(read.changes.changes.files())?;
            Ok(Opening::Read(read, files, events))
        }
    }
}

fn read_diff_files(changes: &[FileChange]) -> Result<HashMap<String, DiffFile>, DiffParseError> {
    let files = changes.iter();
    files
        .map(|change| Ok((change.path.clone(), read_diff_file(change)?)))
        .collect()
}

pub(super) fn read_diff_file(change: &FileChange) -> Result<DiffFile, DiffParseError> {
    // A file without text shows what git wrote about it. The names git has for its content say nothing to a reader.
    let has_text = change.patch.lines().any(|line| line.starts_with("@@"));
    let patch = if has_text {
        Cow::Borrowed(&change.patch)
    } else {
        let lines = change.patch.split_inclusive('\n');
        Cow::Owned(lines.filter(|line| !line.starts_with("index ")).collect())
    };
    let file = DiffFile::parse(&patch)?.into_iter().next();
    Ok(file.expect("a patch that can be read has a file in it"))
}

pub(super) fn in_order(changes: &Changes, files: &HashMap<String, DiffFile>) -> Vec<DiffFile> {
    changes
        .files()
        .iter()
        .map(|change| files[&change.path].clone())
        .collect()
}

/// A new diff, set up the way the user likes to read.
pub(super) fn new_diff(
    files: Vec<DiffFile>,
    settings: &Settings,
    cx: &mut Context<DiffState>,
) -> DiffState {
    DiffState::new(files, cx)
        .with_mode(diff_mode(settings.side_by_side))
        .with_context_lines(Some(settings.lines_around_change))
        .with_expansion_lines(settings.lines_to_unfold)
}

pub(super) fn diff_mode(side_by_side: bool) -> DiffMode {
    if side_by_side {
        DiffMode::Split
    } else {
        DiffMode::Unified
    }
}

pub(super) fn scroll_to_top(diff: &Entity<DiffState>, cx: &mut App) {
    diff.update(cx, |diff, cx| {
        if let Some(first) = diff.files().first().map(|file| file.path().clone()) {
            diff.scroll_to_file(&first, cx);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_every_kind_of_change_git_writes() {
        for (path, patch) in [
            (
                "empty.txt",
                "diff --git a/empty.txt b/empty.txt\nnew file mode 100644\n",
            ),
            (
                "logo.png",
                "diff --git a/logo.png b/logo.png\nnew file mode 100644\nindex 000..1ab\n\
                 Binary files /dev/null and b/logo.png differ\n",
            ),
            (
                "a new file.txt",
                "diff --git a/a new file.txt b/a new file.txt\nnew file mode 100644\n\
                 --- /dev/null\n+++ b/a new file.txt\n@@ -0,0 +1,1 @@\n+one\n",
            ),
            // It became a link, which Offleash writes itself.
            (
                "CLAUDE.md",
                "diff --git a/CLAUDE.md b/CLAUDE.md\nold mode 100644\nnew mode 120000\n\
                 --- a/CLAUDE.md\n+++ b/CLAUDE.md\n@@ -1,1 +1,1 @@\n-text\n+AGENTS.md\n\
                 \\ No newline at end of file\n",
            ),
            // Only what is new since a review, which Offleash writes itself.
            (
                "again.txt",
                "--- a/again.txt\n+++ b/again.txt\n@@ -1,2 +1,2 @@\n one\n-two\n+2\n",
            ),
            (
                "new name.txt",
                "diff --git a/old.txt b/new name.txt\nsimilarity index 100%\n\
                 rename from old.txt\nrename to new name.txt\n",
            ),
        ] {
            let change = FileChange {
                path: path.to_owned(),
                patch: patch.to_owned(),
                changed_at: None,
                is_generated: false,
            };
            assert_eq!(read_diff_file(&change).unwrap().path().as_str(), path);
        }
    }
}
