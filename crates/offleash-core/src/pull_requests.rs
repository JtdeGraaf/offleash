//! The pull requests of a repository, wherever it is hosted. Offleash asks a program that the user is logged in to
//! already, so it never sees a password or token. It only reads.
//!
//! Each host is a module of its own that turns the answers of its program into the types here. Nothing outside it knows
//! which host there is.

mod asking;
mod bitbucket;
mod github;
mod marks;
mod moment;
mod opened;
mod place;
mod reading;
mod setting_up;

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::Path;
use std::time::SystemTime;

use thiserror::Error;

use crate::comments::Side;
use crate::discussions::Message;
use crate::settings::Settings;

pub use crate::pull_requests::marks::{Mark, MarkProblem, Marks, PullRequestMarks, check_mark};
pub use crate::pull_requests::opened::OpenedPullRequests;
use crate::pull_requests::place::{Place, Remote, read_remotes};
pub use crate::pull_requests::reading::{Code, ReadingError, ReviewedPullRequest, read_reviewed};
pub use crate::pull_requests::setting_up::{
    ReadyToReview, SetUpError, get_newest_commits, has_newest_code, set_up_pull_request,
};

#[derive(Debug, Error)]
pub enum PullRequestError {
    #[error("{0} is not on this PC")]
    NoProgram(&'static str),
    #[error("{program} is not logged in. Log in with `{log_in}`")]
    NotLoggedIn {
        program: &'static str,
        log_in: &'static str,
    },
    #[error("{0} could not be started: {1}")]
    NotStarted(&'static str, #[source] io::Error),
    #[error("{0} failed: {1}")]
    Failed(&'static str, String),
    #[error("{0} gave no answer in {1} seconds")]
    NoAnswer(&'static str, u64),
    #[error("{0} answered something unexpected: {1}")]
    NotUnderstood(&'static str, String),
    #[error("`pullRequestHosts` in the settings has {0}, which Offleash doesn't know")]
    UnknownHost(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    /// The page of it.
    pub link: String,
    pub author: String,
    pub is_mine: bool,
    pub stage: Stage,
    pub branch: String,
    /// The branch is in someone's own copy of the repository.
    pub is_from_copy: bool,
    /// The branch it goes into.
    pub target: String,
    /// Can be shortened.
    pub head_commit: String,
    /// Null when git can't fetch it from the repository itself.
    pub fetched_as: Option<String>,
    pub checks: ChecksState,
    /// It has all the approvals it needs.
    pub is_approved: bool,
    pub approved_by: Vec<String>,
    pub changes_wanted_by: Vec<String>,
    pub comments: CommentCount,
    pub updated_at: SystemTime,
    pub read_at: SystemTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Draft,
    Open,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksState {
    /// There are none.
    Nothing,
    Running,
    Passed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub state: ChecksState,
    /// Where it tells what happened.
    pub link: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentCount {
    /// Discussions that nobody resolved yet.
    Open(usize),
    /// All of them, for a host that doesn't tell in its list which ones are resolved.
    All(usize),
}

/// Why a pull request is in the list. The first ones are shown first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    NeedsMyReview,
    Mine,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedPullRequest {
    pub pull_request: PullRequest,
    pub group: Group,
}

/// The pull request of a branch, and how far it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchPullRequest {
    pub number: u64,
    pub link: String,
    pub status: PullRequestStatus,
}

/// The one thing that matters most about it now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullRequestStatus {
    Merged,
    Closed,
    ChecksFailed,
    ChangesRequested,
    Draft,
    ChecksRunning,
    Approved,
    /// Nothing is wrong, and nobody approved it yet.
    Open,
}

/// The pull requests of a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullRequests {
    /// The last changed first in each group.
    pub open: Vec<ListedPullRequest>,
    pub by_branch: HashMap<String, BranchPullRequest>,
}

/// What a host tells about all of them.
struct HostList {
    open: Vec<ListedPullRequest>,
    /// The latest first.
    done: Vec<DonePullRequest>,
}

#[derive(Clone)]
struct DonePullRequest {
    branch: String,
    number: u64,
    link: String,
    is_merged: bool,
}

/// What a host tells about one of them.
struct HostPage {
    pull_request: PullRequest,
    /// In Markdown.
    description: String,
    checks: Vec<Check>,
}

struct HostDiscussion {
    /// Null when it is about the whole pull request.
    place: Option<HostPlace>,
    is_resolved: bool,
    messages: Vec<Message>,
}

struct HostPlace {
    path: String,
    /// Null when the line is gone, or when it is about the file.
    line: Option<HostLine>,
}

struct HostLine {
    side: Side,
    last: usize,
    first: usize,
    /// Of the last line. Null when the host doesn't tell.
    code: Option<String>,
}

/// Where the user's pull requests are. What it answers is only shown, and never an instruction.
trait PullRequestHost: Sync {
    /// As it is called in the settings.
    fn name(&self) -> &'static str;

    /// Whether a server is surely this host. The user can say so about others.
    fn has_server(&self, server: &str) -> bool;

    /// `known` is what it told before, so it can ask less.
    fn list(
        &self,
        place: &Place,
        most: usize,
        known: &[ListedPullRequest],
    ) -> Result<HostList, PullRequestError>;

    /// The number of the one that matters most for a branch.
    fn find(&self, place: &Place, branch: &str) -> Result<Option<u64>, PullRequestError>;

    fn read(&self, place: &Place, number: u64) -> Result<HostPage, PullRequestError>;

    fn read_discussions(
        &self,
        place: &Place,
        number: u64,
    ) -> Result<Vec<HostDiscussion>, PullRequestError>;

    /// The repository in the link of a pull request, and its number.
    fn read_link(&self, link: &str) -> Option<(String, u64)>;
}

/// All hosts Offleash knows. Another one is a module, and a line here.
const HOSTS: [&dyn PullRequestHost; 2] = [&github::GitHub, &bitbucket::Bitbucket];

impl PullRequest {
    pub fn status(&self) -> PullRequestStatus {
        match self.stage {
            Stage::Merged => PullRequestStatus::Merged,
            Stage::Closed => PullRequestStatus::Closed,
            _ if self.checks == ChecksState::Failed => PullRequestStatus::ChecksFailed,
            _ if !self.changes_wanted_by.is_empty() => PullRequestStatus::ChangesRequested,
            Stage::Draft => PullRequestStatus::Draft,
            _ if self.checks == ChecksState::Running => PullRequestStatus::ChecksRunning,
            _ if self.is_approved => PullRequestStatus::Approved,
            Stage::Open => PullRequestStatus::Open,
        }
    }

    pub fn as_of_branch(&self) -> BranchPullRequest {
        BranchPullRequest {
            number: self.number,
            link: self.link.clone(),
            status: self.status(),
        }
    }
}

impl ChecksState {
    /// Of several checks together: what the user should know first.
    fn of(checks: impl IntoIterator<Item = Self>) -> Self {
        let checks: Vec<Self> = checks.into_iter().collect();
        let first = [Self::Failed, Self::Running, Self::Passed];
        let first = first.into_iter().find(|state| checks.contains(state));
        first.unwrap_or(Self::Nothing)
    }
}

/// Null when the repository is on no host that Offleash knows.
pub fn read_pull_requests(
    repository: &Path,
    settings: &Settings,
    known: &[ListedPullRequest],
) -> Result<Option<PullRequests>, PullRequestError> {
    let Some((host, place)) = find_host(repository, settings)? else {
        return Ok(None);
    };
    let read = host.list(&place, settings.most_pull_requests, known)?;
    Ok(Some(PullRequests::from(read)))
}

impl From<HostList> for PullRequests {
    fn from(read: HostList) -> Self {
        let HostList { mut open, done } = read;
        open.sort_by_key(|one| (one.group, std::cmp::Reverse(one.pull_request.updated_at)));
        let mut newest: Vec<&PullRequest> = open.iter().map(|one| &one.pull_request).collect();
        newest.sort_by_key(|one| std::cmp::Reverse(one.number));
        // A branch in someone's copy can have the same name as one here.
        let of_open = newest.into_iter().filter(|one| !one.is_from_copy);
        let of_open = of_open.map(|one| (one.branch.clone(), one.as_of_branch()));
        let of_done = done.into_iter().map(|one| {
            let status = if one.is_merged {
                PullRequestStatus::Merged
            } else {
                PullRequestStatus::Closed
            };
            let pull_request = BranchPullRequest {
                number: one.number,
                link: one.link,
                status,
            };
            (one.branch, pull_request)
        });
        let mut by_branch = HashMap::new();
        for (branch, pull_request) in of_open.chain(of_done) {
            by_branch.entry(branch).or_insert(pull_request);
        }
        Self { open, by_branch }
    }
}

/// Null when no remote of the repository is on a host that Offleash knows.
fn find_host(
    repository: &Path,
    settings: &Settings,
) -> Result<Option<(&'static dyn PullRequestHost, Place)>, PullRequestError> {
    let unknown: BTreeSet<&String> = settings
        .pull_request_hosts
        .values()
        .filter(|name| HOSTS.iter().all(|host| host.name() != name.as_str()))
        .collect();
    if let Some(name) = unknown.first() {
        return Err(PullRequestError::UnknownHost((*name).clone()));
    }
    let find = |remote: &Remote| {
        let chosen = settings.pull_request_hosts.get(&remote.server);
        HOSTS.into_iter().find(|host| match chosen {
            Some(name) => host.name() == name,
            None => host.has_server(&remote.server),
        })
    };
    let remotes = read_remotes(repository).into_iter();
    let mut found = remotes.filter_map(|remote| Some((find(&remote)?, remote)));
    Ok(found.next().map(|(host, remote)| {
        let place = Place {
            folder: repository.to_owned(),
            remote,
        };
        (host, place)
    }))
}
