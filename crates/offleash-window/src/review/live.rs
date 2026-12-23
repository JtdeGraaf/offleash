use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::SystemTime;

use async_channel::{Receiver, unbounded};
use globset::GlobSet;
use gpui_kit::component::diff::{
    DiffFile, DiffLinePosition, DiffMode, DiffParseError, DiffSide, DiffState,
};
use gpui_kit::{App, AppContext as _, Context, Entity, Window, px};
use offleash_core::arrangement::{ArrangedGroup, Arrangements};
use offleash_core::changes::{Changes, Edit, FileChange, read_changes};
use offleash_core::comments::{CommentStore, WorktreeKey};
use offleash_core::companions::{MissingFile, PastChanges};
use offleash_core::database::DatabaseError;
use offleash_core::git::{GitError, find_worktree_root};
use offleash_core::groups::{Group, Grouping, group_changes};
use offleash_core::inbox::{Worktree, find_worktree, read_branch};
use offleash_core::index::{Index, IndexUpdate};
use offleash_core::language::Languages;
use offleash_core::moved::{MovedCode, find_moved_code};
use offleash_core::reviewed::{Progress, ReviewState, ReviewedFiles, save_progress};
use offleash_core::settings::{
    FileKinds, HistorySettings, MovedCodeSettings, Settings, SettingsError, SettingsFile,
};
use offleash_core::version::Version;
use offleash_core::watch::{EditedPaths, WatchEvent, WorktreeWatch, watch_worktree};
use rust_i18n::t;
use thiserror::Error;

use crate::comments::follow_line;
use crate::error_text::ErrorText;
use crate::review::groups::{EasyToMiss, Page};
use crate::side_panel::{ListedChange, ListedGroup, SidePanel};

/// The changes on screen, and everything known about them.
pub(super) struct LiveChanges {
    pub(super) root: PathBuf,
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
    pub(super) arrangements: Arrangements,
    pub(super) worktree: WorktreeKey,
    /// What an AI tool arranged, also while our own groups are shown.
    pub(super) arranged: Vec<ArrangedGroup>,
    pub(super) shows_own_groups: bool,
    pub(super) easy_to_miss_paths: Vec<String>,
    /// Files that usually change along with one that did.
    pub(super) missing: Vec<MissingFile>,
    pub(super) moved: Vec<MovedCode>,
    pub(super) easy_to_miss: Vec<EasyToMiss>,
    pub(super) page: Page,
    pub(super) side_panel: Entity<SidePanel>,
    pub(super) reviewed: ReviewedFiles,
    /// The files that need no more attention, for the marks above them.
    pub(super) reviewed_paths: Rc<HashSet<String>>,
    /// Files that changed again after their review, with only what is new.
    pub(super) since_review: HashMap<String, SinceReview>,
    /// The ones of those the reader wants to see whole.
    pub(super) shown_whole: HashSet<String>,
    pub(super) latest_edit: Option<DiffLinePosition>,
    /// Higher after every change of the code on screen.
    pub(super) code_version: Cell<usize>,
    pub(super) settings: Settings,
}

/// A file with only what is new since its review. Its old lines are from the review, not from the base.
pub(super) struct SinceReview {
    pub(super) change: FileChange,
    pub(super) file: DiffFile,
}

/// What there is to show when a review opens.
pub(super) enum Opening {
    Look(Box<FirstLook>),
    /// Another branch is checked out by now. This is what the worktree is.
    Moved(Worktree),
}

/// Everything read when a worktree opens.
pub(super) struct FirstLook {
    pub(super) source: Source,
    pub(super) index: Index,
    pub(super) changes: Changes,
    pub(super) files: HashMap<String, DiffFile>,
    pub(super) settings: Settings,
    pub(super) grouped: GroupedChanges,
    pub(super) arrangements: Arrangements,
    pub(super) arranged: Vec<ArrangedGroup>,
    pub(super) comments: CommentStore,
    pub(super) worktree: WorktreeKey,
    pub(super) reviewed: ReviewedFiles,
    /// The reason when new edits can't be noticed. Null for a branch in git, which has no edits.
    pub(super) watch: Option<Result<(WorktreeWatch, Receiver<WatchEvent>), String>>,
}

/// Where the changes come from.
#[derive(Clone)]
pub struct Source {
    data_folder: Arc<Path>,
    pub root: PathBuf,
    pub version: Version,
    /// Null when a commit is checked out.
    branch: Option<String>,
    base: String,
    lines_around_change: usize,
    generated_files: GlobSet,
    file_kinds: FileKinds,
    languages: Arc<Languages>,
    past: Arc<PastChanges>,
    history: HistorySettings,
    moved_code: MovedCodeSettings,
}

pub(super) struct GroupedChanges {
    pub(super) grouping: Grouping,
    pub(super) missing: Vec<MissingFile>,
    pub(super) moved: Vec<MovedCode>,
}

/// What there is to show after an edit.
pub(super) enum Latest {
    Look(LatestLook),
    /// Another branch is checked out, or the base is gone. This is what the worktree is now.
    Moved(Worktree),
}

/// What a worktree looks like after an edit.
pub(super) struct LatestLook {
    changes: Vec<FileChange>,
    code: Code,
}

enum Code {
    Changed(IndexUpdate),
    All(Index),
}

/// A worktree that is being watched. Watching stops when this is dropped.
pub(super) struct Watched {
    pub(super) source: Source,
    pub(super) events: Receiver<WatchEvent>,
    pub(super) _watch: WorktreeWatch,
}

#[derive(Debug, Error)]
pub(super) enum ReviewError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Comments(#[from] DatabaseError),
    #[error(transparent)]
    NotUnderstood(#[from] DiffParseError),
}

impl ErrorText for ReviewError {
    fn text(&self) -> String {
        match self {
            Self::Git(error) => error.text(),
            Self::Settings(error) => error.text(),
            Self::Comments(error) => error.text(),
            Self::NotUnderstood(error) => t!(
                "error.changes_not_understood",
                line = error.line(),
                reason = error.message()
            )
            .to_string(),
        }
    }
}

impl Source {
    /// Files outside the changes count too: a merge brings in code that links lead to.
    pub(super) fn look_again(&self, edited: &EditedPaths) -> Result<Latest, ReviewError> {
        if read_branch(&self.root) != self.branch {
            return self.find_again();
        }
        let changes = match read_changes(
            &self.root,
            &self.version,
            &self.base,
            self.lines_around_change,
            &self.generated_files,
        ) {
            Err(GitError::NotFound(_)) => return self.find_again(),
            changes => changes?,
        };
        let code = match edited {
            EditedPaths::Known(paths) => {
                Code::Changed(IndexUpdate::read(&self.root, paths, &self.languages))
            }
            EditedPaths::Unknown => Code::All(Index::of_repository(
                &self.root,
                &self.version,
                self.languages.clone(),
            )?),
        };
        Ok(Latest::Look(LatestLook { changes, code }))
    }

    fn find_again(&self) -> Result<Latest, ReviewError> {
        let settings = SettingsFile::in_folder(&self.data_folder).read()?;
        Ok(Latest::Moved(find_worktree(&self.root, &settings)?))
    }

    pub(super) fn group(
        &self,
        index: &Index,
        changes: &[FileChange],
        arranged: &[ArrangedGroup],
    ) -> GroupedChanges {
        GroupedChanges {
            grouping: group_changes(index, changes, &self.file_kinds, arranged),
            missing: self
                .past
                .find_missing(&self.root, &self.version, changes, &self.history),
            moved: find_moved_code(changes, &self.moved_code),
        }
    }
}

impl LiveChanges {
    /// For the side panel and long names.
    pub(super) fn has_room(&self, window: &Window) -> bool {
        window.viewport_size().width >= px(self.settings.side_panel_from_width as f32)
    }

    /// Folds what doesn't need attention, and unfolds what does again.
    pub(super) fn fold(&self, change: &FileChange, cx: &mut App) {
        for diff in self.diffs() {
            self.fold_in(diff, change, cx);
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
        self.code_version.set(self.code_version.get() + 1);
        let top = diff.read(cx).top_visible_line(DiffSide::Modified);
        let top = top.and_then(|top| follow_line(&top, &before, &files));
        diff.update(cx, |diff, cx| diff.set_files(files.clone(), cx));
        for file in &files {
            let path = file.path().as_str();
            let Some(change) = self.find_change(path) else {
                continue;
            };
            // A generated file the reader unfolded stays that way.
            if is_new(path) || (edited.contains(path) && !change.is_generated) {
                self.fold_in(diff, change, cx);
            }
        }
        // Folding moves the view, so this comes last.
        diff.update(cx, |diff, cx| {
            if let Some(top) = top
                && !diff.is_file_collapsed(top.path())
            {
                diff.scroll_to_line(top, cx);
            }
        });
    }

    fn fold_in(&self, diff: &Entity<DiffState>, change: &FileChange, cx: &mut App) {
        let is_done = self.reviewed.state_of(change) == ReviewState::Reviewed;
        diff.update(cx, |diff, cx| {
            diff.set_file_collapsed(&change.path, is_done || change.is_generated, cx);
        });
    }

    pub(super) fn find_change(&self, path: &str) -> Option<&FileChange> {
        self.changes
            .files()
            .iter()
            .find(|change| change.path == path)
    }

    pub(super) fn find_since_review(&mut self) {
        let lines_around = self.settings.hidden_lines_around_change;
        self.since_review = self
            .changes
            .files()
            .iter()
            .filter_map(|change| {
                let change = self.reviewed.since_review(change, lines_around)?;
                // If it can't be shown, the whole change is.
                let file = read_diff_file(&change).ok()?;
                Some((change.path.clone(), SinceReview { change, file }))
            })
            .collect();
    }

    pub(super) fn list_changes(&mut self, cx: &mut App) {
        let listed: Vec<ListedChange> = self
            .changes
            .files()
            .iter()
            .map(|change| {
                let file = &self.files[&change.path];
                ListedChange {
                    path: change.path.clone().into(),
                    added: file.additions(),
                    removed: file.deletions(),
                    state: self.reviewed.state_of(change),
                    is_generated: change.is_generated,
                }
            })
            .collect();
        let reviewed_paths = listed
            .iter()
            .filter(|change| change.state == ReviewState::Reviewed)
            .map(|change| change.path.to_string());
        self.reviewed_paths = Rc::new(reviewed_paths.collect());
        self.listed_groups = self.list_groups(&listed);
        self.easy_to_miss = self.list_easy_to_miss();
        let (groups, page) = (self.listed_groups.clone(), self.page.listed());
        self.side_panel.update(cx, |panel, cx| {
            panel.show_changes(listed, cx);
            panel.show_groups(groups, page, cx);
        });
    }

    pub(super) fn remember_progress(&self, cx: &App) {
        let changes = self.changes.files().iter();
        let to_review = || changes.clone().filter(|change| !change.is_generated);
        let is_reviewed = |change: &&FileChange| self.reviewed_paths.contains(&change.path);
        let progress = Progress {
            reviewed: to_review().filter(is_reviewed).count(),
            files: to_review().count(),
        };
        let (worktree, branch) = (self.worktree.clone(), self.source.branch.clone());
        let data_folder = self.source.data_folder.clone();
        cx.background_spawn(async move {
            let _ = save_progress(&data_folder, &worktree, branch.as_deref(), progress);
        })
        .detach();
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
            Code::Changed(update) => Arc::make_mut(&mut self.index).take_over(update),
            Code::All(index) => self.index = Arc::new(index),
        }
        self.files = files;
        let edits = self.changes.update(latest.changes, SystemTime::now());
        self.find_since_review();
        Ok(edits)
    }
}

pub(super) fn look_first(
    data_folder: Arc<Path>,
    folder: &Path,
    version: Version,
    branch: Option<String>,
    base: &str,
) -> Result<Opening, ReviewError> {
    let settings = SettingsFile::in_folder(&data_folder).read()?;
    let root = find_worktree_root(folder)?;
    if version == Version::Worktree && read_branch(&root) != branch {
        return Ok(Opening::Moved(find_worktree(&root, &settings)?));
    }
    // Watching starts before reading, so no edit falls in between.
    let watch = (version == Version::Worktree).then(|| {
        let (sender, events) = unbounded();
        watch_worktree(root.clone(), base, &settings.watch, move |event| {
            // Nobody listens any more once the review is closed.
            let _ = sender.try_send(event);
        })
        .map(|watch| (watch, events))
        .map_err(|error| error.to_string())
    });

    let changes = Changes::new(read_changes(
        &root,
        &version,
        base,
        settings.hidden_lines_around_change,
        &settings.generated_files,
    )?);
    let files = changes
        .files()
        .iter()
        .map(|change| Ok((change.path.clone(), read_diff_file(change)?)))
        .collect::<Result<_, DiffParseError>>()?;
    let languages = Languages::load().expect("the built-in language files are valid");
    let (index, past) = thread::scope(|scope| {
        let past = scope.spawn(|| PastChanges::read(&root, &version, base, &settings));
        let index = Index::of_repository(&root, &version, languages);
        (
            index,
            past.join().expect("reading the history never panics"),
        )
    });
    let (index, past) = (index?, past?);
    let source = Source {
        data_folder: data_folder.clone(),
        languages: index.languages(),
        generated_files: settings.generated_files.clone(),
        file_kinds: settings.file_kinds.clone(),
        lines_around_change: settings.hidden_lines_around_change,
        branch: branch.clone(),
        base: base.to_owned(),
        root: root.clone(),
        version: version.clone(),
        past: Arc::new(past),
        history: settings.history.clone(),
        moved_code: settings.moved_code.clone(),
    };
    let worktree = WorktreeKey::find(&root).ok_or_else(|| GitError::NotAWorktree(root.clone()))?;
    let arrangements = Arrangements::open(&data_folder)?;
    // An AI tool arranges the changes in the worktree, not those of another branch.
    let arranged = match &version {
        Version::Worktree => arrangements.read(&worktree)?,
        Version::Branch { .. } => Vec::new(),
    };
    let grouped = source.group(&index, changes.files(), &arranged);
    Ok(Opening::Look(Box::new(FirstLook {
        source,
        index,
        changes,
        files,
        grouped,
        arrangements,
        arranged,
        comments: CommentStore::open(&data_folder)?,
        reviewed: ReviewedFiles::open(&data_folder, worktree.clone(), branch.as_deref(), base)?,
        worktree,
        settings,
        watch,
    })))
}

pub(super) fn read_diff_file(change: &FileChange) -> Result<DiffFile, DiffParseError> {
    let file = DiffFile::parse(&change.patch)?.into_iter().next();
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

/// Shows some code above the line as well, as far as the diff has it.
pub fn jump_to_line(
    diff: &mut DiffState,
    line: &DiffLinePosition,
    lines_above: usize,
    cx: &mut Context<DiffState>,
) {
    let first_line = line.line().saturating_sub(lines_above).max(1);
    let top = (first_line..=line.line())
        .map(|number| DiffLinePosition::new(line.path().clone(), line.side(), number))
        .find(|position| diff.has_line(position));
    if let Some(top) = top {
        // Unfolds the line itself. The lines above it can be in sight while it is not.
        diff.scroll_to_line(line.clone(), cx);
        diff.scroll_to_line(top, cx);
    }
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
                "diff --git a/logo.png b/logo.png\nnew file mode 100644\n\
                 Binary files /dev/null and b/logo.png differ\n",
            ),
            (
                "a new file.txt",
                "diff --git a/a new file.txt b/a new file.txt\nnew file mode 100644\n\
                 --- /dev/null\n+++ b/a new file.txt\n@@ -0,0 +1,1 @@\n+one\n",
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
