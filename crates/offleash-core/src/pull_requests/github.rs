//! Pull requests on GitHub, through its own program `gh`.

use std::thread;
use std::time::SystemTime;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::comments::Side;
use crate::discussions::Message;
use crate::pull_requests::asking::HostProgram;
use crate::pull_requests::moment::read_moment;
use crate::pull_requests::place::Place;
use crate::pull_requests::{
    Check, ChecksState, CommentCount, DonePullRequest, Group, HostDiscussion, HostLine, HostList,
    HostPage, HostPlace, ListedPullRequest, PullRequest, PullRequestError, PullRequestHost, Stage,
};

const PROGRAM: HostProgram = HostProgram {
    name: "gh",
    log_in: "gh auth login",
    environment: &[("GH_PROMPT_DISABLED", "1"), ("GH_NO_UPDATE_NOTIFIER", "1")],
    removed_environment: &["GH_FORCE_TTY", "GH_DEBUG", "CLICOLOR_FORCE"],
};
const SERVER: &str = "github.com";
/// For whoever can only use the port of websites.
const SSH_SERVER: &str = "ssh.github.com";
/// It gives no more at once.
const MOST_AT_ONCE: usize = 100;
/// What it calls an author that is gone.
const NOBODY: &str = "ghost";

/// Everything the list and the page of a pull request both show.
const FIELDS: &str = "
fragment fields on PullRequest {
  number title url state isDraft author { login } viewerDidAuthor
  headRefName baseRefName headRefOid isCrossRepository updatedAt reviewDecision
  latestOpinionatedReviews(first: 20) { nodes { author { login } state } }
  reviewThreads(first: 100) { nodes { isResolved } }
}";
const LIST: &str = "
query($owner: String!, $repository: String!, $most: Int!, $asked: String!) {
  repository(owner: $owner, name: $repository) {
    open: pullRequests(states: OPEN, first: $most, orderBy: {field: UPDATED_AT, direction: DESC}) {
      nodes {
        ...fields
        commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
      }
    }
    done: pullRequests(states: [MERGED, CLOSED], first: 100, orderBy: {field: CREATED_AT, direction: DESC}) {
      nodes { number url state headRefName isCrossRepository }
    }
  }
  asked: search(type: ISSUE, first: 100, query: $asked) {
    nodes { ... on PullRequest {
      ...fields
      commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
    } }
  }
}";
const OF_BRANCH: &str = "
query($owner: String!, $repository: String!, $branch: String!) {
  repository(owner: $owner, name: $repository) {
    pullRequests(headRefName: $branch, first: 20, orderBy: {field: CREATED_AT, direction: DESC}) {
      nodes { number url state headRefName isCrossRepository }
    }
  }
}";
const PAGE: &str = "
query($owner: String!, $repository: String!, $number: Int!) {
  repository(owner: $owner, name: $repository) {
    pullRequest(number: $number) {
      ...fields
      body
      commits(last: 1) { nodes { commit { statusCheckRollup {
        state
        contexts(first: 100) { nodes {
          ... on CheckRun { name status conclusion detailsUrl }
          ... on StatusContext { context state targetUrl }
        } }
      } } } }
    }
  }
}";
const THREADS: &str = "
query($owner: String!, $repository: String!, $number: Int!, $endCursor: String) {
  repository(owner: $owner, name: $repository) {
    pullRequest(number: $number) {
      reviewThreads(first: 50, after: $endCursor) {
        pageInfo { hasNextPage endCursor }
        nodes {
          isResolved path line startLine diffSide
          comments(first: 100) { nodes { author { login } body url createdAt diffHunk } }
        }
      }
    }
  }
}";
/// Of the pull request itself, and what is written above a review.
const ON_EVERYTHING: [&str; 2] = ["comments", "reviews"];

pub(super) struct GitHub;

impl PullRequestHost for GitHub {
    fn name(&self) -> &'static str {
        "github"
    }

    fn has_server(&self, server: &str) -> bool {
        // An own server of a company, or a name from the settings of SSH.
        server.starts_with("github.") || server == SSH_SERVER || server.ends_with(".ghe.com")
    }

    fn list(
        &self,
        place: &Place,
        most: usize,
        _known: &[ListedPullRequest],
    ) -> Result<HostList, PullRequestError> {
        let most = format!("most={}", most.min(MOST_AT_ONCE));
        let asked = format!(
            "asked=repo:{} is:pr is:open review-requested:@me",
            place.remote.path()
        );
        let more = ["-F", &most, "-f", &asked];
        let read: Read<ListedRepository> = ask(place, &format!("{LIST}{FIELDS}"), &more)?;
        Ok(read.data.into_list())
    }

    fn find(&self, place: &Place, branch: &str) -> Result<Option<u64>, PullRequestError> {
        let branch = format!("branch={branch}");
        let read: Read<InRepository<OfBranch>> = ask(place, OF_BRANCH, &["-f", &branch])?;
        let found = read.data.repository.pull_requests.nodes.into_iter();
        let found: Vec<ShortPullRequest> = found.filter(|one| !one.is_cross_repository).collect();
        let open = found.iter().find(|one| one.state == State::Open);
        Ok(open.or(found.first()).map(|one| one.number))
    }

    fn read(&self, place: &Place, number: u64) -> Result<HostPage, PullRequestError> {
        let number = format!("number={number}");
        let query = format!("{PAGE}{FIELDS}");
        let read: Read<InRepository<OnePullRequest<GivenPage>>> =
            ask(place, &query, &["-F", &number])?;
        Ok(read.data.repository.pull_request.into_page())
    }

    fn read_discussions(
        &self,
        place: &Place,
        number: u64,
    ) -> Result<Vec<HostDiscussion>, PullRequestError> {
        // Each has pages of its own. After each other they take three times as long.
        thread::scope(|scope| {
            let whole =
                ON_EVERYTHING.map(|kind| scope.spawn(move || read_whole(place, number, kind)));
            let mut discussions = read_threads(place, number)?;
            for reading in whole {
                discussions.extend(reading.join().expect("reading comments never panics")?);
            }
            Ok(discussions)
        })
    }

    fn read_link(&self, link: &str) -> Option<(String, u64)> {
        let (_, path) = link.strip_prefix("https://")?.split_once('/')?;
        let parts: Vec<&str> = path.split(['/', '?', '#']).collect();
        let [owner, repository, "pull", number, ..] = *parts else {
            return None;
        };
        Some((format!("{owner}/{repository}"), number.parse().ok()?))
    }
}

fn read_threads(place: &Place, number: u64) -> Result<Vec<HostDiscussion>, PullRequestError> {
    let number = format!("number={number}");
    let more = ["--paginate", "-F", &number];
    let pages: Vec<Read<InRepository<OnePullRequest<Threads>>>> = ask_pages(place, THREADS, &more)?;
    let threads = pages.into_iter();
    let threads = threads.flat_map(|page| page.data.repository.pull_request.review_threads.nodes);
    Ok(threads.map(Thread::into_discussion).collect())
}

/// `kind` is one of `ON_EVERYTHING`.
fn read_whole(
    place: &Place,
    number: u64,
    kind: &str,
) -> Result<Vec<HostDiscussion>, PullRequestError> {
    let query = format!(
        "query($owner: String!, $repository: String!, $number: Int!, $endCursor: String) {{
          repository(owner: $owner, name: $repository) {{
            pullRequest(number: $number) {{
              written: {kind}(first: 100, after: $endCursor) {{
                pageInfo {{ hasNextPage endCursor }}
                nodes {{ author {{ login }} body url createdAt }}
              }}
            }}
          }}
        }}"
    );
    let number = format!("number={number}");
    let more = ["--paginate", "-F", &number];
    let pages: Vec<Read<InRepository<OnePullRequest<Written>>>> = ask_pages(place, &query, &more)?;
    let written = pages.into_iter();
    let written = written.flat_map(|page| page.data.repository.pull_request.written.nodes);
    let discussions = written.map(|comment| HostDiscussion {
        place: None,
        is_resolved: false,
        messages: vec![comment.into_message()],
    });
    Ok(discussions.collect())
}

fn ask<T: DeserializeOwned>(
    place: &Place,
    query: &str,
    more: &[&str],
) -> Result<T, PullRequestError> {
    let mut pages = ask_pages(place, query, more)?;
    pages.pop().ok_or(PROGRAM.not_understood("nothing"))
}

/// One answer for each page.
fn ask_pages<T: DeserializeOwned>(
    place: &Place,
    query: &str,
    more: &[&str],
) -> Result<Vec<T>, PullRequestError> {
    let remote = &place.remote;
    // SSH can have another name for the server, such as `github.com-work`.
    let is_public = remote.server.starts_with(SERVER) || remote.server == SSH_SERVER;
    let server = if is_public { SERVER } else { &remote.server };
    // The program can be behind a script of Windows, which takes no more than one line.
    let query: Vec<&str> = query.split_whitespace().collect();
    let query = format!("query={}", query.join(" "));
    let owner = format!("owner={}", remote.owner);
    let repository = format!("repository={}", remote.repository);
    let arguments = ["api", "graphql", "--hostname", server];
    let filled_in = ["-f", &query, "-f", &owner, "-f", &repository];
    let arguments = [&arguments[..], &filled_in, more].concat();
    let arguments: Vec<String> = arguments.into_iter().map(str::to_owned).collect();
    let finished = PROGRAM.ask(&place.folder, &arguments)?;
    if finished.is_success {
        return read_pages(&finished.answer);
    }
    // It says so when nobody is logged in, and when the login is not valid any more.
    if finished.reason.contains(PROGRAM.log_in) {
        return Err(PROGRAM.not_logged_in());
    }
    Err(PROGRAM.failed(finished.reason))
}

fn read_pages<T: DeserializeOwned>(answer: &[u8]) -> Result<Vec<T>, PullRequestError> {
    let pages = serde_json::Deserializer::from_slice(answer).into_iter();
    let pages: Result<Vec<T>, _> = pages.collect();
    pages.map_err(|reason| PROGRAM.not_understood(reason))
}

#[derive(Deserialize)]
struct Read<T> {
    data: T,
}

#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<T>,
}

#[derive(Deserialize)]
struct InRepository<T> {
    repository: T,
}

#[derive(Deserialize)]
struct ListedRepository {
    repository: OpenAndDone,
    asked: Nodes<GivenPullRequest>,
}

#[derive(Deserialize)]
struct OpenAndDone {
    open: Nodes<GivenPullRequest>,
    done: Nodes<ShortPullRequest>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OfBranch {
    pull_requests: Nodes<ShortPullRequest>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OnePullRequest<T> {
    pull_request: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShortPullRequest {
    number: u64,
    url: String,
    state: State,
    head_ref_name: String,
    is_cross_repository: bool,
}

#[derive(Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "UPPERCASE")]
enum State {
    Open,
    Closed,
    Merged,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GivenPullRequest {
    number: u64,
    title: String,
    url: String,
    state: State,
    is_draft: bool,
    author: Option<Author>,
    viewer_did_author: bool,
    head_ref_name: String,
    base_ref_name: String,
    head_ref_oid: String,
    is_cross_repository: bool,
    updated_at: String,
    /// Null when nobody has to review it.
    review_decision: Option<String>,
    latest_opinionated_reviews: Option<Nodes<Review>>,
    review_threads: Nodes<Resolved>,
    commits: Nodes<LastCommit>,
}

#[derive(Deserialize)]
struct GivenPage {
    body: String,
    #[serde(flatten)]
    pull_request: GivenPullRequest,
}

#[derive(Deserialize)]
struct Author {
    login: String,
}

#[derive(Deserialize)]
struct Review {
    author: Option<Author>,
    state: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Resolved {
    is_resolved: bool,
}

#[derive(Deserialize)]
struct LastCommit {
    commit: Commit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
struct Rollup {
    state: String,
    /// Null when it was not asked for.
    contexts: Option<Nodes<GivenCheck>>,
}

/// Two kinds in one: a check run has a status and a conclusion, and an older commit status has only a state.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GivenCheck {
    name: Option<String>,
    context: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
    details_url: Option<String>,
    target_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Threads {
    review_threads: Nodes<Thread>,
}

#[derive(Deserialize)]
struct Written {
    written: Nodes<GivenComment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    is_resolved: bool,
    path: String,
    /// Null when the line is gone.
    line: Option<usize>,
    start_line: Option<usize>,
    diff_side: String,
    comments: Nodes<GivenComment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GivenComment {
    author: Option<Author>,
    body: String,
    url: String,
    created_at: String,
    /// The end is the line itself.
    diff_hunk: Option<String>,
}

impl ListedRepository {
    fn into_list(self) -> HostList {
        let asked: Vec<u64> = self.asked.nodes.iter().map(|it| it.number).collect();
        let mut open = self.repository.open.nodes;
        // One that waits for the user can be older than all that are listed.
        for one in self.asked.nodes {
            if open.iter().all(|known| known.number != one.number) {
                open.push(one);
            }
        }
        let open = open.into_iter().map(|given| {
            let pull_request = given.into_pull_request();
            let group = if pull_request.is_mine {
                Group::Mine
            } else if asked.contains(&pull_request.number) {
                Group::NeedsMyReview
            } else {
                Group::Other
            };
            ListedPullRequest {
                pull_request,
                group,
            }
        });
        let done = self.repository.done.nodes.into_iter();
        let done = done.filter(|one| !one.is_cross_repository);
        let done = done.map(|one| DonePullRequest {
            branch: one.head_ref_name,
            number: one.number,
            link: one.url,
            is_merged: one.state == State::Merged,
        });
        HostList {
            open: open.collect(),
            done: done.collect(),
        }
    }
}

impl GivenPage {
    fn into_page(self) -> HostPage {
        let commits = self.pull_request.commits.nodes.iter();
        let rollups = commits.filter_map(|last| last.commit.status_check_rollup.as_ref());
        let checks = rollups.filter_map(|rollup| rollup.contexts.as_ref());
        let checks = checks.flat_map(|checks| &checks.nodes).map(Check::from);
        let checks = checks.collect();
        HostPage {
            checks,
            description: self.body,
            pull_request: self.pull_request.into_pull_request(),
        }
    }
}

impl GivenPullRequest {
    fn into_pull_request(self) -> PullRequest {
        let reviews = self.latest_opinionated_reviews;
        let reviews = reviews.map(|reviews| reviews.nodes).unwrap_or_default();
        let who = |state: &str| -> Vec<String> {
            let reviews = reviews.iter().filter(|review| review.state == state);
            reviews.map(|review| name_of(&review.author)).collect()
        };
        let approved_by = who("APPROVED");
        let changes_wanted_by = who("CHANGES_REQUESTED");
        let checks = self.commits.nodes.first();
        let checks = checks.and_then(|last| last.commit.status_check_rollup.as_ref());
        let now = SystemTime::now();
        PullRequest {
            number: self.number,
            title: self.title,
            link: self.url,
            author: name_of(&self.author),
            is_mine: self.viewer_did_author,
            stage: match self.state {
                State::Merged => Stage::Merged,
                State::Closed => Stage::Closed,
                State::Open if self.is_draft => Stage::Draft,
                State::Open => Stage::Open,
            },
            branch: self.head_ref_name,
            is_from_copy: self.is_cross_repository,
            target: self.base_ref_name,
            head_commit: self.head_ref_oid,
            // Also for a branch in someone's copy, and one that is deleted.
            fetched_as: Some(format!("refs/pull/{}/head", self.number)),
            checks: checks.map_or(ChecksState::Nothing, |rollup| read_state(&rollup.state)),
            is_approved: match self.review_decision.as_deref() {
                Some(decision) => decision == "APPROVED",
                None => !approved_by.is_empty(),
            },
            approved_by,
            changes_wanted_by,
            comments: CommentCount::Open(
                self.review_threads
                    .nodes
                    .iter()
                    .filter(|thread| !thread.is_resolved)
                    .count(),
            ),
            updated_at: read_moment(&self.updated_at).unwrap_or(now),
            read_at: now,
        }
    }
}

fn name_of(author: &Option<Author>) -> String {
    let login = author.as_ref().map(|author| author.login.as_str());
    login.unwrap_or(NOBODY).to_owned()
}

/// Of a check run that ended, of a commit status, and of all of them together.
fn read_state(state: &str) -> ChecksState {
    match state {
        "FAILURE" | "ERROR" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => {
            ChecksState::Failed
        }
        "PENDING" | "EXPECTED" => ChecksState::Running,
        // One that was skipped or cancelled stops nobody.
        _ => ChecksState::Passed,
    }
}

impl From<&GivenCheck> for Check {
    fn from(given: &GivenCheck) -> Self {
        let state = match (&given.status, &given.conclusion, &given.state) {
            (Some(status), ..) if status != "COMPLETED" => ChecksState::Running,
            (_, Some(state), _) | (_, None, Some(state)) => read_state(state),
            (_, None, None) => ChecksState::Passed,
        };
        let name = given.name.as_ref().or(given.context.as_ref());
        Self {
            name: name.cloned().unwrap_or_default(),
            state,
            link: given.details_url.clone().or(given.target_url.clone()),
        }
    }
}

impl Thread {
    fn into_discussion(self) -> HostDiscussion {
        let hunk = self.comments.nodes.first();
        let hunk = hunk.and_then(|comment| comment.diff_hunk.as_deref());
        // Every line starts with whether it is new.
        let code = hunk.and_then(|hunk| hunk.lines().last()?.get(1..).map(str::to_owned));
        let line = self.line.map(|last| HostLine {
            side: if self.diff_side == "LEFT" {
                Side::Old
            } else {
                Side::New
            },
            last,
            first: self.start_line.unwrap_or(last),
            code,
        });
        let messages = self.comments.nodes.into_iter();
        HostDiscussion {
            place: Some(HostPlace {
                path: self.path,
                line,
            }),
            is_resolved: self.is_resolved,
            messages: messages.map(GivenComment::into_message).collect(),
        }
    }
}

impl GivenComment {
    fn into_message(self) -> Message {
        Message {
            author: name_of(&self.author),
            text: self.body,
            link: self.url,
            written_at: read_moment(&self.created_at).unwrap_or(SystemTime::UNIX_EPOCH),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::pull_requests::{PullRequestStatus, PullRequests};

    fn given(number: u64, more: Value) -> Value {
        let mut one = json!({
            "number": number, "title": "Add login", "url": format!("https://github.com/a/b/pull/{number}"),
            "state": "OPEN", "isDraft": false, "author": { "login": "kim" }, "viewerDidAuthor": false,
            "headRefName": "login", "baseRefName": "main", "headRefOid": "12ab",
            "isCrossRepository": false, "updatedAt": "2026-01-03T10:00:00Z", "reviewDecision": null,
            "latestOpinionatedReviews": { "nodes": [] }, "reviewThreads": { "nodes": [] },
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": null } }] }
        });
        let more = more.as_object().unwrap().clone();
        one.as_object_mut().unwrap().extend(more);
        one
    }

    fn done(number: u64, state: &str) -> Value {
        json!({
            "number": number, "url": "https://github.com/a/b", "state": state,
            "headRefName": "login", "isCrossRepository": false
        })
    }

    fn list(open: Vec<Value>, done: Vec<Value>, asked: &[u64]) -> PullRequests {
        let asked: Vec<Value> = asked
            .iter()
            .map(|number| given(*number, json!({})))
            .collect();
        let answer = json!({ "data": {
            "repository": { "open": { "nodes": open }, "done": { "nodes": done } },
            "asked": { "nodes": asked }
        } });
        let read: Read<ListedRepository> = serde_json::from_value(answer).unwrap();
        read.data.into_list().into()
    }

    #[test]
    fn one_that_waits_for_me_is_listed_however_old_it_is() {
        let read = list(vec![given(9, json!({}))], Vec::new(), &[2]);

        let found: Vec<(u64, Group)> = read
            .open
            .iter()
            .map(|one| (one.pull_request.number, one.group))
            .collect();
        assert_eq!(found, [(2, Group::NeedsMyReview), (9, Group::Other)]);
    }

    fn status(more: Value) -> PullRequestStatus {
        list(vec![given(1, more)], Vec::new(), &[]).by_branch["login"].status
    }

    fn checks(state: &str) -> Value {
        json!({ "nodes": [{ "commit": { "statusCheckRollup": { "state": state } } }] })
    }

    #[test]
    fn tells_what_matters_most() {
        let approved = json!({ "nodes": [{ "author": { "login": "sam" }, "state": "APPROVED" }] });
        let refused = json!({ "nodes": [{ "author": null, "state": "CHANGES_REQUESTED" }] });

        assert_eq!(status(json!({})), PullRequestStatus::Open);
        assert_eq!(
            status(json!({ "commits": checks("FAILURE"), "isDraft": true })),
            PullRequestStatus::ChecksFailed
        );
        assert_eq!(
            status(json!({ "commits": checks("PENDING"), "reviewDecision": "APPROVED" })),
            PullRequestStatus::ChecksRunning
        );
        assert_eq!(
            status(json!({ "commits": checks("SUCCESS") })),
            PullRequestStatus::Open
        );
        assert_eq!(status(json!({ "isDraft": true })), PullRequestStatus::Draft);
        assert_eq!(
            status(json!({ "reviewDecision": "APPROVED" })),
            PullRequestStatus::Approved
        );
        assert_eq!(
            status(json!({ "latestOpinionatedReviews": approved })),
            PullRequestStatus::Approved
        );
        // One approval is not always enough.
        assert_eq!(
            status(
                json!({ "latestOpinionatedReviews": approved, "reviewDecision": "REVIEW_REQUIRED" })
            ),
            PullRequestStatus::Open
        );
        assert_eq!(
            status(json!({ "latestOpinionatedReviews": refused, "isDraft": true })),
            PullRequestStatus::ChangesRequested
        );
    }

    #[test]
    fn what_needs_my_review_goes_first_and_then_mine() {
        let threads = json!({ "nodes": [{ "isResolved": true }, { "isResolved": false }] });
        let newer = json!({ "updatedAt": "2026-01-04T10:00:00Z", "reviewThreads": threads });
        let listed = list(
            vec![
                given(1, json!({})),
                given(2, json!({ "viewerDidAuthor": true })),
                given(3, json!({})),
                given(4, newer),
            ],
            Vec::new(),
            &[1, 4],
        );

        let shown = listed.open.iter();
        let shown: Vec<(u64, Group)> = shown
            .map(|one| (one.pull_request.number, one.group))
            .collect();
        assert_eq!(
            shown,
            [
                (4, Group::NeedsMyReview),
                (1, Group::NeedsMyReview),
                (2, Group::Mine),
                (3, Group::Other)
            ]
        );
        assert_eq!(listed.open[0].pull_request.comments, CommentCount::Open(1));
    }

    #[test]
    fn an_open_one_goes_before_a_newer_closed_one_and_copies_do_not_count() {
        let copy = json!({ "isCrossRepository": true });
        let listed = list(
            vec![given(9, copy), given(6, json!({})), given(7, json!({}))],
            vec![done(8, "CLOSED")],
            &[],
        );
        assert_eq!(listed.by_branch["login"].number, 7);

        let merged = list(Vec::new(), vec![done(5, "MERGED"), done(4, "CLOSED")], &[]);
        assert_eq!(merged.by_branch["login"].status, PullRequestStatus::Merged);
    }

    #[test]
    fn a_page_tells_the_checks_by_name() {
        let checks = json!({ "nodes": [{ "commit": { "statusCheckRollup": {
            "state": "FAILURE",
            "contexts": { "nodes": [
                { "name": "build", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "https://a/1" },
                { "name": "test", "status": "IN_PROGRESS", "conclusion": null, "detailsUrl": null },
                { "context": "old", "state": "SUCCESS", "targetUrl": "https://a/3" }
            ] }
        } } }] });
        let page = given(1, json!({ "body": "Why", "commits": checks }));
        let page: GivenPage = serde_json::from_value(page).unwrap();

        let page = page.into_page();

        assert_eq!(page.description, "Why");
        assert_eq!(
            page.pull_request.fetched_as.as_deref(),
            Some("refs/pull/1/head")
        );
        let checks: Vec<_> = page
            .checks
            .iter()
            .map(|it| (it.name.as_str(), it.state))
            .collect();
        assert_eq!(
            checks,
            [
                ("build", ChecksState::Failed),
                ("test", ChecksState::Running),
                ("old", ChecksState::Passed)
            ]
        );
        assert_eq!(page.checks[2].link.as_deref(), Some("https://a/3"));
    }

    #[test]
    fn a_thread_keeps_its_line_with_its_code() {
        let thread: Thread = serde_json::from_value(json!({
            "isResolved": true, "path": "a.rs", "line": 12, "startLine": 10, "diffSide": "LEFT",
            "comments": { "nodes": [{
                "author": null, "body": "Why?", "url": "https://a/1",
                "createdAt": "2026-01-03T10:00:00Z", "diffHunk": "@@ -1 +1 @@\n old\n-  let a = 1;"
            }] }
        }))
        .unwrap();

        let discussion = thread.into_discussion();

        assert!(discussion.is_resolved);
        assert_eq!(discussion.messages[0].author, "ghost");
        let line = discussion.place.unwrap().line.unwrap();
        assert_eq!((line.side, line.first, line.last), (Side::Old, 10, 12));
        assert_eq!(line.code.as_deref(), Some("  let a = 1;"));
    }

    #[test]
    fn a_link_tells_the_repository_and_the_number() {
        let read = |link| GitHub.read_link(link);

        let expected = Some(("a/b".to_owned(), 7));
        assert_eq!(read("https://github.com/a/b/pull/7"), expected);
        assert_eq!(read("https://git.shop.com/a/b/pull/7/files#x"), expected);
        assert_eq!(read("https://github.com/a/b/issues/7"), None);
        assert_eq!(read("https://github.com/a/b"), None);
    }
}
