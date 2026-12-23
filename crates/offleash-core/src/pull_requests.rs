//! What GitHub says about the pull request of a branch, asked through the user's own GitHub CLI. That one is logged in
//! already, so Offleash never sees a password or token. It only reads.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::process::Stdio;

use serde::Deserialize;
use thiserror::Error;

use crate::git::read_git;
use crate::program::{ProgramError, find_program, hidden_command, take_answer};

const PROGRAM: &str = "gh.exe";
const FIELDS: &str = "number,url,headRefName,isCrossRepository,state,isDraft,reviewDecision";
/// Enough to find the merged ones that still have a worktree.
const MOST_PULL_REQUESTS: &str = "100";

#[derive(Debug, Error)]
pub enum PullRequestError {
    #[error("the GitHub CLI could not be started: {0}")]
    NotStarted(#[source] io::Error),
    #[error("the GitHub CLI failed: {0}")]
    Failed(String),
    #[error("GitHub gave no answer in {0} seconds")]
    NoAnswer(u64),
    #[error("the GitHub CLI answered something unexpected: {0}")]
    NotUnderstood(#[from] serde_json::Error),
}

impl From<ProgramError> for PullRequestError {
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
    pub url: String,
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

pub type PullRequestsByBranch = HashMap<String, PullRequest>;

/// The pull requests of a repository. Empty when it is not on GitHub or this PC has no GitHub CLI.
pub fn read_pull_requests(repository: &Path) -> Result<PullRequestsByBranch, PullRequestError> {
    // Asking for the checks of old ones as well takes GitHub several times as long.
    let with_checks = format!("{FIELDS},statusCheckRollup");
    let open = list(repository, &["--state", "open", "--json", &with_checks])?;
    let all = list(repository, &["--state", "all", "--json", FIELDS])?;
    Ok(by_branch(open.into_iter().chain(all)))
}

/// The pull request of one branch. Null when there is none, or for the reasons above.
pub fn read_pull_request(
    repository: &Path,
    branch: &str,
) -> Result<Option<PullRequest>, PullRequestError> {
    let fields = format!("{FIELDS},statusCheckRollup");
    let found = list(
        repository,
        &["--state", "all", "--head", branch, "--json", &fields],
    )?;
    Ok(by_branch(found).remove(branch))
}

fn list(repository: &Path, arguments: &[&str]) -> Result<Vec<ListedPullRequest>, PullRequestError> {
    let Some(program) = find_program(PROGRAM).filter(|_| is_on_github(repository)) else {
        return Ok(Vec::new());
    };
    let running = hidden_command(program)
        .args(["pr", "list", "--limit", MOST_PULL_REQUESTS])
        .args(arguments)
        .current_dir(repository)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(PullRequestError::NotStarted)?;
    Ok(serde_json::from_slice(&take_answer(running)?)?)
}

fn is_on_github(repository: &Path) -> bool {
    // Git fails when there is no remote at all.
    read_git(
        repository,
        &["config", "--get-regexp", r"^remote\..*\.url$"],
    )
    .is_ok_and(|remotes| remotes.contains("github."))
}

/// An open one goes before a closed one, and a new one before an old one. That is also the order they come in.
fn by_branch(listed: impl IntoIterator<Item = ListedPullRequest>) -> PullRequestsByBranch {
    let mut found: HashMap<String, ListedPullRequest> = HashMap::new();
    for one in listed {
        // A branch in a fork can have the same name as one here.
        if one.is_cross_repository {
            continue;
        }
        match found.get(&one.head_ref_name) {
            Some(known) if known.state == State::Open || one.state != State::Open => {}
            _ => {
                found.insert(one.head_ref_name.clone(), one);
            }
        }
    }
    found
        .into_iter()
        .map(|(branch, one)| {
            let status = one.status();
            let ListedPullRequest { number, url, .. } = one;
            let pull_request = PullRequest {
                number,
                url,
                status,
            };
            (branch, pull_request)
        })
        .collect()
}

/// As the GitHub CLI writes it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedPullRequest {
    number: u64,
    url: String,
    head_ref_name: String,
    is_cross_repository: bool,
    state: State,
    is_draft: bool,
    /// Empty when nobody has to review it.
    review_decision: String,
    /// Null when it was not asked for.
    status_check_rollup: Option<Vec<Check>>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
enum State {
    Open,
    Closed,
    Merged,
}

/// Two kinds in one: a check run has a status and a conclusion, and an older commit status has only a state.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    name: Option<String>,
    context: Option<String>,
    workflow_name: Option<String>,
    /// Text in a form that sorts by time.
    started_at: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
}

impl Check {
    fn has_failed(&self) -> bool {
        let result = self.conclusion.as_deref().or(self.state.as_deref());
        matches!(
            result,
            Some("FAILURE" | "ERROR" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE")
        )
    }

    fn is_running(&self) -> bool {
        match (self.status.as_deref(), self.state.as_deref()) {
            (Some(status), _) => status != "COMPLETED",
            (None, state) => matches!(state, Some("PENDING" | "EXPECTED")),
        }
    }
}

impl ListedPullRequest {
    fn status(&self) -> PullRequestStatus {
        let checks = self.latest_checks();
        match self.state {
            State::Merged => PullRequestStatus::Merged,
            State::Closed => PullRequestStatus::Closed,
            State::Open if checks.iter().any(|check| check.has_failed()) => {
                PullRequestStatus::ChecksFailed
            }
            State::Open if self.review_decision == "CHANGES_REQUESTED" => {
                PullRequestStatus::ChangesRequested
            }
            State::Open if self.is_draft => PullRequestStatus::Draft,
            State::Open if checks.iter().any(|check| check.is_running()) => {
                PullRequestStatus::ChecksRunning
            }
            State::Open if self.review_decision == "APPROVED" => PullRequestStatus::Approved,
            State::Open => PullRequestStatus::Open,
        }
    }

    /// A check that ran again is listed twice.
    fn latest_checks(&self) -> Vec<&Check> {
        let mut latest: HashMap<_, &Check> = HashMap::new();
        for check in self.status_check_rollup.iter().flatten() {
            let name = (&check.workflow_name, &check.name, &check.context);
            let known = latest.entry(name).or_insert(check);
            if check.started_at > known.started_at {
                *known = check;
            }
        }
        latest.into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn listed(number: u64, state: &str, more: Value) -> Value {
        let mut one = json!({
            "number": number, "url": "https://github.com/a/b", "headRefName": "step-1",
            "isCrossRepository": false, "state": state, "isDraft": false, "reviewDecision": ""
        });
        let more = more.as_object().unwrap().clone();
        one.as_object_mut().unwrap().extend(more);
        one
    }

    fn read(listed: Value) -> Option<PullRequest> {
        by_branch(serde_json::from_value::<Vec<ListedPullRequest>>(listed).unwrap())
            .remove("step-1")
    }

    fn status(more: Value) -> PullRequestStatus {
        read(json!([listed(1, "OPEN", more)])).unwrap().status
    }

    fn check_run(started_at: &str, status: &str, conclusion: &str) -> Value {
        json!({
            "name": "build", "workflowName": "CI", "startedAt": started_at,
            "status": status, "conclusion": conclusion
        })
    }

    #[test]
    fn tells_what_matters_most() {
        let failed = check_run("1", "COMPLETED", "FAILURE");
        let running = check_run("2", "IN_PROGRESS", "");
        let passed = check_run("3", "COMPLETED", "SUCCESS");
        let old_status = json!({ "context": "ci/build", "state": "PENDING" });
        let checks = |checks: &[&Value]| json!({ "statusCheckRollup": checks });

        assert_eq!(status(json!({})), PullRequestStatus::Open);
        assert_eq!(status(checks(&[&failed])), PullRequestStatus::ChecksFailed);
        assert_eq!(
            status(checks(&[&failed, &running])),
            PullRequestStatus::ChecksRunning
        );
        assert_eq!(status(checks(&[&passed, &failed])), PullRequestStatus::Open);
        assert_eq!(
            status(checks(&[&old_status])),
            PullRequestStatus::ChecksRunning
        );
        assert_eq!(status(json!({ "isDraft": true })), PullRequestStatus::Draft);
        assert_eq!(
            status(json!({ "reviewDecision": "APPROVED" })),
            PullRequestStatus::Approved
        );
        assert_eq!(
            status(json!({ "isDraft": true, "reviewDecision": "CHANGES_REQUESTED" })),
            PullRequestStatus::ChangesRequested
        );
    }

    #[test]
    fn an_open_one_goes_before_a_newer_closed_one_and_forks_do_not_count() {
        let found = read(json!([
            listed(9, "OPEN", json!({ "isCrossRepository": true })),
            listed(8, "CLOSED", json!({})),
            listed(7, "OPEN", json!({})),
            listed(6, "MERGED", json!({})),
        ]));
        assert_eq!(found.unwrap().number, 7);

        let merged = read(json!([
            listed(5, "MERGED", json!({})),
            listed(4, "CLOSED", json!({}))
        ]));
        assert_eq!(merged.unwrap().status, PullRequestStatus::Merged);
    }
}
