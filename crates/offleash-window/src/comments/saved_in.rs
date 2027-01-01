use std::path::PathBuf;

use offleash_core::comments::{
    About, Comment, CommentError, CommentStore, NewComment, WorktreeKey,
};
use offleash_core::discussions::{Discussion, Discussions};
use offleash_core::git::read_git;
use offleash_core::version::Version;

/// Where the comments of a worktree are kept.
pub struct SavedIn {
    pub store: CommentStore,
    pub discussions: Discussions,
    pub worktree: WorktreeKey,
    pub root: PathBuf,
    pub code: ShownCode,
    /// Null until they were read.
    pub known_version: Option<i64>,
    /// How often it was read.
    pub reads: usize,
}

/// What is saved for a worktree.
pub(super) struct ReadComments {
    /// A higher one was read later. Two answers can reach the window in the other order.
    pub number: usize,
    pub history: Vec<Comment>,
    /// The page of someone else's pull request. Null for the user's own work.
    pub pull_request: Option<String>,
    /// What others said on the pull request before.
    pub discussions: Vec<Discussion>,
}

/// The code that is on screen.
#[derive(Clone)]
pub struct ShownCode {
    pub version: Version,
    /// Null when a commit is checked out.
    pub branch: Option<String>,
}

impl ShownCode {
    /// A comment without a branch is about what is in the worktree.
    pub(super) fn has(&self, comment: &Comment) -> bool {
        match &comment.branch {
            None => self.version == Version::Worktree,
            branch => *branch == self.branch,
        }
    }
}

impl SavedIn {
    pub(super) fn read(&mut self) -> Result<ReadComments, CommentError> {
        self.reads += 1;
        let branch = self.code.branch.as_deref();
        Ok(ReadComments {
            number: self.reads,
            history: self.store.read_all(&self.worktree)?,
            pull_request: self.store.pull_request_of(&self.worktree)?,
            discussions: self.discussions.read(&self.worktree, branch)?,
        })
    }

    /// Null when nothing is different. After a mistake it reads everything again.
    pub(super) fn read_changed(&mut self) -> Result<Option<ReadComments>, CommentError> {
        let known_version = self.known_version.take();
        let version = self.store.version()?;
        let changed = if known_version == Some(version) {
            None
        } else {
            Some(self.read()?)
        };
        self.known_version = Some(version);
        Ok(changed)
    }

    /// Gives its number.
    pub(super) fn add(
        &self,
        about: &About,
        text: &str,
        is_held: bool,
    ) -> Result<i64, CommentError> {
        let commit = self.read_commit();
        let comment = NewComment {
            commit: &commit,
            branch: self.code.branch.as_deref(),
            about,
            text,
            is_held,
        };
        self.store.add(&self.worktree, &comment)
    }

    /// What the user asks an agent with a button.
    pub(super) fn add_request(
        &self,
        text: &str,
        asks_about: Option<i64>,
    ) -> Result<i64, CommentError> {
        let commit = self.read_commit();
        let request = NewComment {
            commit: &commit,
            branch: self.code.branch.as_deref(),
            about: &About::Everything,
            text,
            is_held: false,
        };
        self.store.add_request(&self.worktree, &request, asks_about)
    }

    /// Empty in a new repository, which has no commit yet.
    fn read_commit(&self) -> String {
        let tip = self.code.version.tip();
        read_git(&self.root, &["rev-parse", "--verify", tip])
            .map(|commit| commit.trim_end().to_owned())
            .unwrap_or_default()
    }

    pub(super) fn move_to_lines(&self, moves: &[(i64, usize)]) -> Result<(), CommentError> {
        moves
            .iter()
            .try_for_each(|(id, line)| self.store.move_to_line(*id, *line))
    }
}
