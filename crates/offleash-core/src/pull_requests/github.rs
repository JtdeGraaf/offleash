//! Pull requests on GitHub, asked through the user's own GitHub CLI. That one is logged in already, so Offleash never sees
//! a password or token.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;

use serde::Deserialize;

use crate::program::{find_program, hidden_command, take_answer};
use crate::pull_requests::{Host, HostProblem, PullRequest, PullRequestStatus};

const PROGRAM: &str = "gh.exe";
const FIELDS: &str = "number,title,url,headRefName,headRefOid,baseRefName,isCrossRepository,state,isDraft,reviewDecision";
/// Asking for the checks of old ones as well takes GitHub several times as long.
const FIELDS_OF_CHECKS: &str = "statusCheckRollup";
/// Enough to find the merged ones that still have a worktree.
const MOST_PULL_REQUESTS: &str = "100";

pub(super) struct GitHub;

impl Host for GitHub {
    fn name(&self) -> &'static str {
        "GitHub"
    }

    /// A company can have its own, such as `github.example.com`.
    fn has_server(&self, server: &str) -> bool {
        server.starts_with("github.")
    }

    fn read_open(&self, repository: &Path) -> Result<Vec<PullRequest>, HostProblem> {
        list(repository, &["--state", "open"], true)
    }

    fn read_latest(&self, repository: &Path) -> Result<Vec<PullRequest>, HostProblem> {
        list(repository, &["--state", "all"], false)
    }

    fn read_of_branch(
        &self,
        repository: &Path,
        branch: &str,
    ) -> Result<Vec<PullRequest>, HostProblem> {
        list(repository, &["--state", "all", "--head", branch], true)
    }
}

/// Empty when this PC has no GitHub CLI.
fn list(
    repository: &Path,
    filter: &[&str],
    with_checks: bool,
) -> Result<Vec<PullRequest>, HostProblem> {
    let Some(program) = find_program(PROGRAM) else {
        return Ok(Vec::new());
    };
    let fields = if with_checks {
        format!("{FIELDS},{FIELDS_OF_CHECKS}")
    } else {
        FIELDS.to_owned()
    };
    let running = hidden_command(program)
        .args(["pr", "list", "--limit", MOST_PULL_REQUESTS])
        .args(["--json", &fields])
        .args(filter)
        .current_dir(repository)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(HostProblem::NotStarted)?;
    let listed: Vec<ListedPullRequest> = serde_json::from_slice(&take_answer(running)?)?;
    Ok(listed.into_iter().map(PullRequest::from).collect())
}

/// As the GitHub CLI writes it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedPullRequest {
    number: u64,
    title: String,
    url: String,
    head_ref_name: String,
    head_ref_oid: String,
    base_ref_name: String,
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

impl From<ListedPullRequest> for PullRequest {
    fn from(listed: ListedPullRequest) -> Self {
        Self {
            status: listed.status(),
            number: listed.number,
            title: listed.title,
            url: listed.url,
            branch: listed.head_ref_name,
            commit: listed.head_ref_oid,
            base: listed.base_ref_name,
            is_from_fork: listed.is_cross_repository,
        }
    }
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

    fn read(more: Value) -> PullRequest {
        let mut listed = json!({
            "number": 7, "title": "Log in", "url": "https://github.com/a/b/pull/7", "headRefName": "step-2",
            "headRefOid": "abc", "baseRefName": "step-1", "isCrossRepository": false, "state": "OPEN",
            "isDraft": false, "reviewDecision": ""
        });
        let more = more.as_object().unwrap().clone();
        listed.as_object_mut().unwrap().extend(more);
        serde_json::from_value::<ListedPullRequest>(listed)
            .unwrap()
            .into()
    }

    fn status(more: Value) -> PullRequestStatus {
        read(more).status
    }

    #[test]
    fn reads_what_the_github_cli_writes() {
        assert_eq!(
            read(json!({})),
            PullRequest {
                number: 7,
                title: "Log in".to_owned(),
                url: "https://github.com/a/b/pull/7".to_owned(),
                branch: "step-2".to_owned(),
                commit: "abc".to_owned(),
                base: "step-1".to_owned(),
                is_from_fork: false,
                status: PullRequestStatus::Open,
            }
        );
        assert_eq!(
            status(json!({ "state": "MERGED" })),
            PullRequestStatus::Merged
        );
        assert_eq!(
            status(json!({ "state": "CLOSED" })),
            PullRequestStatus::Closed
        );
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
}
