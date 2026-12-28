//! Reads everything a review shows, first all of it and then what an edit changed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use thiserror::Error;

use crate::arrangement::{ArrangedGroup, Arrangements};
use crate::changes::{Changes, FileChange, read_changes};
use crate::commented::{CommentedChanges, CommentedStore};
use crate::comments::{CommentStore, WorktreeKey};
use crate::commits::{CommitTitles, read_commit_titles};
use crate::companions::{MissingFile, PastChanges};
use crate::database::DatabaseError;
use crate::discussions::Discussions;
use crate::git::{GitError, find_worktree_root};
use crate::groups::{Grouping, group_changes};
use crate::inbox::{Worktree, find_worktree, read_branch};
use crate::index::{Index, IndexUpdate};
use crate::language::Languages;
use crate::moved::{MovedCode, find_moved_code};
use crate::outline::{Declaration, join_moved, outline_changes};
use crate::renamed::follow_renames;
use crate::reviewed::{ReviewedFiles, ReviewedStore};
use crate::settings::{Settings, SettingsError, SettingsFile};
use crate::summary::{Summaries, Summary};
use crate::version::{Compared, Version};
use crate::watch::{EditedPaths, WatchEvent, WorktreeWatch, watch_worktree};

#[derive(Debug, Error)]
pub enum LookError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Database(#[from] DatabaseError),
}

/// What to review: a branch, and what it is compared with.
#[derive(Debug, Clone)]
pub struct Comparison {
    /// The worktree it is looked at from, also when the branch is not checked out there.
    pub folder: PathBuf,
    pub version: Version,
    /// Null when a commit is checked out.
    pub branch: Option<String>,
    pub base: String,
}

pub enum FirstLook {
    Read(Box<ReadReview>),
    /// Another branch is checked out by now. This is what the worktree is.
    Moved(Box<Worktree>),
}

/// Everything read when a review opens.
pub struct ReadReview {
    pub changes: ReadChanges,
    pub comments: CommentStore,
    pub discussions: Discussions,
    pub arrangements: Arrangements,
    pub summaries: Summaries,
    pub reviewed: ReviewedStore,
    pub commented: CommentedStore,
    /// The reason when new edits can't be noticed. Null for a branch in git, which has no edits.
    pub watch: Option<Result<WorktreeWatch, String>>,
}

/// The changes, and everything known about them.
pub struct ReadChanges {
    pub source: Source,
    pub index: Index,
    pub changes: Changes,
    pub settings: Settings,
    pub grouped: GroupedChanges,
    pub arranged: Vec<ArrangedGroup>,
    /// Null when no AI tool wrote one.
    pub summary: Option<Summary>,
    pub commits: CommitTitles,
    pub worktree: WorktreeKey,
    pub reviewed: ReviewedFiles,
    /// Null when no comment was sent yet.
    pub commented: Option<CommentedChanges>,
}

/// Where the changes come from.
#[derive(Clone)]
pub struct Source {
    pub data_folder: Arc<Path>,
    pub root: PathBuf,
    pub version: Version,
    /// Null when a commit is checked out.
    pub branch: Option<String>,
    pub base: String,
    settings: Arc<Settings>,
    languages: Arc<Languages>,
    past: Arc<PastChanges>,
}

pub struct GroupedChanges {
    pub grouping: Grouping,
    /// Files that usually change along with one that did.
    pub missing: Vec<MissingFile>,
    pub moved: Vec<MovedCode>,
    /// What changed in each file, by path.
    pub outline: HashMap<String, Vec<Declaration>>,
}

/// What there is to show after an edit.
pub enum Latest {
    Look(LatestLook),
    /// Another branch is checked out, or the base is gone. This is what the worktree is now.
    Moved(Worktree),
}

pub struct LatestLook {
    pub changes: Vec<FileChange>,
    pub commits: CommitTitles,
    pub code: LatestCode,
}

pub enum LatestCode {
    Changed(IndexUpdate),
    All(Index),
}

/// `report` hears about every edit after this, until the watch is dropped.
pub fn look_first(
    data_folder: Arc<Path>,
    comparison: &Comparison,
    report: impl Fn(WatchEvent) + Send + 'static,
) -> Result<FirstLook, LookError> {
    let Comparison {
        folder,
        version,
        branch,
        base,
    } = comparison;
    let settings = SettingsFile::in_folder(&data_folder).read()?;
    let root = find_worktree_root(folder)?;
    if *version == Version::Worktree && read_branch(&root) != *branch {
        return Ok(FirstLook::Moved(Box::new(find_worktree(&root, &settings)?)));
    }
    // Watching starts before reading, so no edit falls in between.
    let watch = (*version == Version::Worktree).then(|| {
        watch_worktree(root.clone(), base, &settings.watch, report)
            .map_err(|error| error.to_string())
    });

    let changes = Changes::new(read_changes(&root, version, base, &settings)?);
    let languages = Languages::load().expect("the built-in language files are valid");
    let (index, past) = thread::scope(|scope| {
        let past = scope.spawn(|| PastChanges::read(&root, version, base, &settings));
        let index = Index::of_repository(&root, version, languages);
        let past = past.join().expect("reading the history never panics");
        (index, past)
    });
    let (index, past) = (index?, past?);
    let source = Source {
        data_folder: data_folder.clone(),
        languages: index.languages(),
        settings: Arc::new(settings.clone()),
        branch: branch.clone(),
        base: base.clone(),
        root: root.clone(),
        version: version.clone(),
        past: Arc::new(past),
    };
    let worktree = WorktreeKey::find(&root).ok_or_else(|| GitError::NotAWorktree(root.clone()))?;
    if let Some(branch) = branch {
        follow_renames(&data_folder, &root, &worktree, branch)?;
    }
    let arrangements = Arrangements::open(&data_folder)?;
    // An AI tool arranges the changes in the worktree, not those of another branch.
    let arranged = match version {
        Version::Worktree => arrangements.read(&worktree, branch.as_deref())?,
        Version::Branch { .. } => Vec::new(),
    };
    let summaries = Summaries::open(&data_folder)?;
    let summary = summaries.read(&worktree, branch.as_deref())?;
    let commits = source.read_commits()?;
    let grouped = source.group(&index, changes.files(), &arranged);
    let reviewed = ReviewedStore::open(&data_folder, worktree.clone(), branch.as_deref(), base)?;
    let commented = CommentedStore::open(&data_folder, worktree.clone(), branch.as_deref(), base)?;
    let changes = ReadChanges {
        source,
        index,
        changes,
        settings,
        grouped,
        arranged,
        summary,
        commits,
        worktree,
        reviewed: reviewed.read()?,
        commented: commented.read()?,
    };
    Ok(FirstLook::Read(Box::new(ReadReview {
        changes,
        comments: CommentStore::open(&data_folder)?,
        discussions: Discussions::open(&data_folder)?,
        arrangements,
        summaries,
        reviewed,
        commented,
        watch,
    })))
}

impl Source {
    pub fn compared(&self) -> Compared<'_> {
        Compared {
            root: &self.root,
            version: &self.version,
            base: &self.base,
        }
    }

    /// Files outside the changes count too: a merge brings in code that links lead to.
    pub fn look_again(&self, edited: &EditedPaths) -> Result<Latest, LookError> {
        if read_branch(&self.root) != self.branch {
            return self.find_again();
        }
        let changes = match read_changes(&self.root, &self.version, &self.base, &self.settings) {
            Err(GitError::NotFound(_)) => return self.find_again(),
            changes => changes?,
        };
        let code = match edited {
            EditedPaths::Known(paths) => {
                LatestCode::Changed(IndexUpdate::read(&self.root, paths, &self.languages))
            }
            EditedPaths::Unknown => LatestCode::All(Index::of_repository(
                &self.root,
                &self.version,
                self.languages.clone(),
            )?),
        };
        Ok(Latest::Look(LatestLook {
            changes,
            commits: self.read_commits()?,
            code,
        }))
    }

    fn read_commits(&self) -> Result<CommitTitles, GitError> {
        let most = self.settings.commits_on_overview;
        read_commit_titles(&self.root, &self.version, &self.base, most)
    }

    fn find_again(&self) -> Result<Latest, LookError> {
        let settings = SettingsFile::in_folder(&self.data_folder).read()?;
        Ok(Latest::Moved(find_worktree(&self.root, &settings)?))
    }

    pub fn group(
        &self,
        index: &Index,
        changes: &[FileChange],
        arranged: &[ArrangedGroup],
    ) -> GroupedChanges {
        let moved = find_moved_code(changes, &self.settings.moved_code);
        let mut outline = outline_changes(index, changes, &self.settings);
        join_moved(&mut outline, &moved);
        GroupedChanges {
            grouping: group_changes(index, changes, &self.settings, arranged),
            missing: self.past.find_missing(
                &self.root,
                &self.version,
                changes,
                &self.settings.history,
            ),
            moved,
            outline,
        }
    }
}
