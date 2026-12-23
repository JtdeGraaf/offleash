//! The pull requests of a repository, wherever it is hosted. It only reads.
//!
//! Each host is a module in `pull_requests/` with its own [`Host`]. Everything else here and in the window is the same for
//! all of them.

mod github;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;

use thiserror::Error;

use crate::git::{GitError, find_missing_commits, read_git};
use crate::program::ProgramError;
use crate::pull_requests::github::GitHub;

/// Every website Offleash can ask. Add a new one here.
const HOSTS: [&dyn Host; 1] = [&GitHub];

/// A website that keeps repositories with pull requests. What it needs but doesn't have, such as a program that isn't
/// installed, gives an empty list and no error.
trait Host: Sync {
    /// How the reader knows it.
    fn name(&self) -> &'static str;

    /// Whether the repositories on this server are its own.
    fn has_server(&self, server: &str) -> bool;

    fn read_open(&self, repository: &Path) -> Result<Vec<PullRequest>, HostProblem>;

    /// Also closed and merged ones, the newest first. Their status can leave out the checks.
    fn read_latest(&self, repository: &Path) -> Result<Vec<PullRequest>, HostProblem>;

    /// Also closed and merged ones, the newest first.
    fn read_of_branch(
        &self,
        repository: &Path,
        branch: &str,
    ) -> Result<Vec<PullRequest>, HostProblem>;
}

#[derive(Debug, Error)]
pub enum PullRequestError {
    #[error("{host}: {problem}")]
    Host {
        host: &'static str,
        problem: HostProblem,
    },
    #[error(transparent)]
    Git(#[from] GitError),
}

#[derive(Debug, Error)]
pub enum HostProblem {
    #[error("its program could not be started: {0}")]
    NotStarted(#[source] io::Error),
    /// With what it says about it.
    #[error("it failed: {0}")]
    Failed(String),
    #[error("it gave no answer in {0} seconds")]
    NoAnswer(u64),
    #[error("it answered something unexpected: {0}")]
    NotUnderstood(#[from] serde_json::Error),
}

impl From<ProgramError> for HostProblem {
    fn from(error: ProgramError) -> Self {
        match error {
            ProgramError::NotStarted(reason) => Self::NotStarted(reason),
            ProgramError::Failed(reason) => Self::Failed(reason),
            ProgramError::NoAnswer(seconds) => Self::NoAnswer(seconds),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    /// The page to open in a browser.
    pub url: String,
    pub branch: String,
    /// The latest one in the branch, as the host has it.
    pub commit: String,
    /// The branch it goes into.
    pub base: String,
    /// Then its branch is in another repository.
    pub is_from_fork: bool,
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

impl PullRequest {
    pub fn is_open(&self) -> bool {
        !matches!(
            self.status,
            PullRequestStatus::Merged | PullRequestStatus::Closed
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPullRequest {
    pub pull_request: PullRequest,
    /// Whether its latest commit is on this PC.
    pub is_fetched: bool,
}

/// What a host knows about one repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullRequests {
    /// The one that matters for each branch, also when it is merged or closed.
    pub by_branch: HashMap<String, PullRequest>,
    /// The ones that go into each other are together, the first to review first. The newest stack comes first.
    pub open: Vec<Vec<OpenPullRequest>>,
}

/// Empty for a repository that is on no host Offleash knows.
pub fn read_pull_requests(repository: &Path) -> Result<PullRequests, PullRequestError> {
    let Some(host) = find_host(repository) else {
        return Ok(PullRequests::default());
    };
    let with_host = |problem| PullRequestError::Host {
        host: host.name(),
        problem,
    };
    let open = host.read_open(repository).map_err(with_host)?;
    let latest = host.read_latest(repository).map_err(with_host)?;
    let commits: Vec<&str> = open.iter().map(|one| one.commit.as_str()).collect();
    let missing = find_missing_commits(repository, &commits)?;
    let stacks = put_in_stacks(open.clone()).into_iter().map(|stack| {
        let stack = stack.into_iter().map(|pull_request| OpenPullRequest {
            is_fetched: !missing.contains(&pull_request.commit),
            pull_request,
        });
        stack.collect()
    });
    Ok(PullRequests {
        open: stacks.collect(),
        by_branch: by_branch(open.into_iter().chain(latest)),
    })
}

/// The pull request of one branch. Null when there is none, or no host Offleash knows.
pub fn read_pull_request(
    repository: &Path,
    branch: &str,
) -> Result<Option<PullRequest>, PullRequestError> {
    let Some(host) = find_host(repository) else {
        return Ok(None);
    };
    let branch = name_on_server(repository, branch)?;
    let found = host
        .read_of_branch(repository, &branch)
        .map_err(|problem| PullRequestError::Host {
            host: host.name(),
            problem,
        })?;
    Ok(by_branch(found).remove(&branch))
}

fn find_host(repository: &Path) -> Option<&'static dyn Host> {
    // Git fails when there is no remote at all.
    let remotes = read_git(
        repository,
        &["config", "--get-regexp", r"^remote\..*\.url$"],
    )
    .ok()?;
    let mut addresses = remotes.lines().filter_map(|line| line.split_once(' '));
    addresses.find_map(|(_, address)| {
        let server = server_of(address).to_lowercase();
        HOSTS.into_iter().find(|host| host.has_server(&server))
    })
}

/// `https://name@github.com/a/b` and `git@github.com:a/b` are both on `github.com`.
fn server_of(address: &str) -> &str {
    let address = address
        .split_once("://")
        .map_or(address, |(_, address)| address);
    let start = address.split('/').next().unwrap_or(address);
    let server = start.rsplit_once('@').map_or(start, |(_, server)| server);
    server.split(':').next().unwrap_or(server)
}

/// `origin/login` is called `login` there.
fn name_on_server(repository: &Path, branch: &str) -> Result<String, GitError> {
    let (own, pushed) = (
        format!("refs/heads/{branch}"),
        format!("refs/remotes/{branch}"),
    );
    let refs = read_git(
        repository,
        &["for-each-ref", "--format=%(refname)", &own, &pushed],
    )?;
    let has = |name: &str| refs.lines().any(|line| line == name);
    let name = match branch.split_once('/') {
        Some((_, name)) if has(&pushed) && !has(&own) => name,
        _ => branch,
    };
    Ok(name.to_owned())
}

/// An open one goes before a closed one, and a new one before an old one. That is also the order they come in.
fn by_branch(listed: impl IntoIterator<Item = PullRequest>) -> HashMap<String, PullRequest> {
    let mut found: HashMap<String, PullRequest> = HashMap::new();
    // A branch in a fork can have the same name as one here.
    for one in listed.into_iter().filter(|one| !one.is_from_fork) {
        match found.get(&one.branch) {
            Some(known) if known.is_open() || !one.is_open() => {}
            _ => {
                found.insert(one.branch.clone(), one);
            }
        }
    }
    found
}

fn put_in_stacks(mut open: Vec<PullRequest>) -> Vec<Vec<PullRequest>> {
    open.sort_by_key(|one| one.number);
    let branches: HashSet<String> = open
        .iter()
        .filter(|one| !one.is_from_fork)
        .map(|one| one.branch.clone())
        .collect();
    let mut stacks = Vec::new();
    while !open.is_empty() {
        // Two that go into each other have no first one.
        let first = open
            .iter()
            .position(|one| !branches.contains(&one.base))
            .unwrap_or(0);
        let mut stack = Vec::new();
        let mut next = vec![open.remove(first)];
        while let Some(one) = next.pop() {
            if !one.is_from_fork {
                let (above, others) = open.into_iter().partition(|other| other.base == one.branch);
                open = others;
                let above: Vec<PullRequest> = above;
                // The oldest one is taken from the end first.
                next.extend(above.into_iter().rev());
            }
            stack.push(one);
        }
        stacks.push(stack);
    }
    stacks.sort_by_key(|stack| stack.iter().map(|one| one.number).max());
    stacks.reverse();
    stacks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull_request(number: u64, branch: &str, base: &str) -> PullRequest {
        PullRequest {
            number,
            title: String::new(),
            url: String::new(),
            branch: branch.to_owned(),
            commit: String::new(),
            base: base.to_owned(),
            is_from_fork: false,
            status: PullRequestStatus::Open,
        }
    }

    fn from_fork(number: u64, branch: &str, base: &str) -> PullRequest {
        PullRequest {
            is_from_fork: true,
            ..pull_request(number, branch, base)
        }
    }

    fn with_status(number: u64, status: PullRequestStatus) -> PullRequest {
        PullRequest {
            status,
            ..pull_request(number, "step-1", "main")
        }
    }

    fn stacks(open: Vec<PullRequest>) -> Vec<Vec<u64>> {
        let numbers = |stack: Vec<PullRequest>| stack.iter().map(|one| one.number).collect();
        put_in_stacks(open).into_iter().map(numbers).collect()
    }

    #[test]
    fn a_stack_is_in_the_order_to_review_and_the_newest_comes_first() {
        let open = vec![
            pull_request(9, "alone", "main"),
            pull_request(8, "step-3", "step-2"),
            pull_request(7, "other-3", "step-2"),
            pull_request(6, "step-1", "main"),
            pull_request(5, "step-2", "step-1"),
            pull_request(4, "old", "main"),
        ];

        assert_eq!(stacks(open), [vec![9], vec![6, 5, 7, 8], vec![4]]);
    }

    #[test]
    fn no_pull_request_is_left_out_or_shown_twice() {
        let circle = vec![pull_request(1, "a", "b"), pull_request(2, "b", "a")];
        assert_eq!(stacks(circle), [[1, 2]]);

        // The branch of a fork is another one, whatever its name.
        let fork = vec![from_fork(1, "main", "main"), pull_request(2, "a", "main")];
        assert_eq!(stacks(fork), [[2], [1]]);
    }

    #[test]
    fn an_open_one_goes_before_a_newer_closed_one_and_forks_do_not_count() {
        let mut found = by_branch([
            from_fork(9, "step-1", "main"),
            with_status(8, PullRequestStatus::Closed),
            with_status(7, PullRequestStatus::Draft),
            with_status(6, PullRequestStatus::Merged),
        ]);
        assert_eq!(found.remove("step-1").unwrap().number, 7);

        let mut merged = by_branch([
            with_status(5, PullRequestStatus::Merged),
            with_status(4, PullRequestStatus::Closed),
        ]);
        assert_eq!(merged.remove("step-1").unwrap().number, 5);
    }

    #[test]
    fn finds_the_server_in_every_kind_of_address() {
        for (address, server) in [
            ("https://github.com/a/b.git", "github.com"),
            ("https://me@bitbucket.org/a/github.io", "bitbucket.org"),
            ("https://me:secret@github.com/a/b", "github.com"),
            ("git@github.com:a/b.git", "github.com"),
            ("ssh://git@git.example.com:7999/a/b", "git.example.com"),
            ("C:/code/shop", "C"),
        ] {
            assert_eq!(server_of(address), server);
        }
    }

    #[test]
    fn every_host_only_has_its_own_servers() {
        let host_of = |server: &str| {
            let host = HOSTS.into_iter().find(|host| host.has_server(server));
            host.map(Host::name)
        };
        assert_eq!(host_of("github.com"), Some("GitHub"));
        assert_eq!(host_of("github.example.com"), Some("GitHub"));
        assert_eq!(host_of("bitbucket.org"), None);
    }
}
