//! Pull requests on Bitbucket Cloud, through Atlassian's own program `twg`.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde::Deserialize;
use serde_json::Value;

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
    name: "twg",
    log_in: "twg login; twg setup bitbucket",
    environment: &[("NO_COLOR", "1")],
    // It changes what the answer looks like.
    removed_environment: &["TWG_AGENT_DEFAULTS"],
};
const SERVER: &str = "bitbucket.org";
/// It reads no more with one command.
const MOST_AT_ONCE: usize = 25;
const MOST_COMMENTS: &str = "500";
/// Bitbucket allows a thousand questions in an hour, and each pull request in the list takes two. One that didn't change is
/// only read again after this long.
const LONGEST_WITHOUT_READING: Duration = Duration::from_secs(30 * 60);
/// A check that starts late or runs again doesn't count as a change of the pull request.
const LONGEST_WITHOUT_CHECKS: Duration = Duration::from_secs(3 * 60);
/// A merged one only matters for the branch that is left behind.
const LONGEST_WITHOUT_MERGED: Duration = Duration::from_secs(10 * 60);

/// What hardly changes, so it isn't asked every time.
static KEPT: Mutex<Kept> = Mutex::new(Kept {
    me: None,
    merged: BTreeMap::new(),
});

struct Kept {
    /// The account of the user.
    me: Option<String>,
    /// By the path of the repository, with when it was read.
    merged: BTreeMap<String, (Instant, Vec<DonePullRequest>)>,
}

pub(super) struct Bitbucket;

impl PullRequestHost for Bitbucket {
    fn name(&self) -> &'static str {
        "bitbucket"
    }

    fn has_server(&self, server: &str) -> bool {
        // SSH can have another name for it, such as `bitbucket.org-work`.
        server.starts_with(SERVER) || server.ends_with(&format!(".{SERVER}"))
    }

    fn list(
        &self,
        place: &Place,
        most: usize,
        known: &[ListedPullRequest],
    ) -> Result<HostList, PullRequestError> {
        let (open, done, me) = thread::scope(|scope| {
            let done = scope.spawn(|| read_merged(place, most));
            let me = scope.spawn(|| find_me(place));
            let open = query(place, "OPEN", most, &[]);
            let never = "asking never panics";
            (open, done.join().expect(never), me.join().expect(never))
        });
        // Without it, a review that waits for the user would look like one of others.
        let (rows, me) = (open?, me?);
        let me = Some(me.as_str());
        let now = SystemTime::now();
        let known: HashMap<u64, &ListedPullRequest> = known
            .iter()
            .filter(|one| is_still_right(&one.pull_request, &rows, now))
            .map(|one| (one.pull_request.number, one))
            .collect();
        let changed = rows.iter().map(|row| row.id);
        let changed: Vec<u64> = changed.filter(|id| !known.contains_key(id)).collect();
        let mut details = read_details(place, &changed)?;
        let open = rows.into_iter().map(|row| match known.get(&row.id) {
            Some(known) => (*known).clone(),
            None => match details.remove(&row.id) {
                Some(given) => given.into_listed(me),
                None => row.into_listed_in_part(me),
            },
        });
        Ok(HostList {
            open: open.collect(),
            done: done?,
        })
    }

    fn find(&self, place: &Place, branch: &str) -> Result<Option<u64>, PullRequestError> {
        for state in ["OPEN", "MERGED"] {
            let found = query(place, state, MOST_AT_ONCE, &["--source", branch])?;
            // The program can also find names that only look like it.
            let mut same = found
                .iter()
                .filter(|one| one.source.branch.name == branch && !one.is_from_copy());
            if let Some(found) = same.next() {
                return Ok(Some(found.id));
            }
        }
        Ok(None)
    }

    fn read(&self, place: &Place, number: u64) -> Result<HostPage, PullRequestError> {
        let (page, me) = thread::scope(|scope| {
            let me = scope.spawn(|| find_me(place));
            let page = read_details(place, &[number]);
            (page, me.join().expect("asking never panics"))
        });
        let missing = || PROGRAM.not_understood(format!("no pull request {number}"));
        let mut page = page?.remove(&number).ok_or_else(missing)?;
        let checks = page.statuses.iter().flatten().map(Check::from).collect();
        Ok(HostPage {
            checks,
            description: page.description.take().unwrap_or_default(),
            pull_request: page.into_listed(Some(&me?)).pull_request,
        })
    }

    fn read_discussions(
        &self,
        place: &Place,
        number: u64,
    ) -> Result<Vec<HostDiscussion>, PullRequestError> {
        let number = number.to_string();
        let comments = ["comment", "query", &number, "--limit", MOST_COMMENTS];
        let comments: Vec<GivenComment> = PROGRAM.understand(ask_about(place, &comments)?)?;
        Ok(put_together(comments))
    }

    fn read_link(&self, link: &str) -> Option<(String, u64)> {
        let (server, path) = link.strip_prefix("https://")?.split_once('/')?;
        let parts: Vec<&str> = path.split(['/', '?', '#']).collect();
        let [owner, repository, "pull-requests", number, ..] = *parts else {
            return None;
        };
        let number = number.parse().ok()?;
        (server == SERVER).then(|| (format!("{owner}/{repository}"), number))
    }
}

/// Whether what was read before still holds.
fn is_still_right(known: &PullRequest, rows: &[GivenPullRequest], now: SystemTime) -> bool {
    let mut rows = rows.iter();
    let is_same = rows.any(|row| {
        let comments = CommentCount::All(row.comment_count.unwrap_or_default());
        row.id == known.number
            && row.changed_at(now) == known.updated_at
            && comments == known.comments
    });
    let longest = match known.checks {
        ChecksState::Running => return false,
        ChecksState::Nothing | ChecksState::Failed => LONGEST_WITHOUT_CHECKS,
        ChecksState::Passed => LONGEST_WITHOUT_READING,
    };
    // The clock can have been set back.
    let age = now.duration_since(known.read_at);
    is_same && age.is_ok_and(|age| age < longest)
}

fn kept() -> MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The account of the user.
fn find_me(place: &Place) -> Result<String, PullRequestError> {
    let known = kept().me.clone();
    if let Some(me) = known {
        return Ok(me);
    }
    let me: Me = PROGRAM.understand(ask(place, &["user", "get"])?)?;
    kept().me = Some(me.account_id.clone());
    Ok(me.account_id)
}

fn read_merged(place: &Place, most: usize) -> Result<Vec<DonePullRequest>, PullRequestError> {
    let path = place.remote.path();
    let known = kept().merged.get(&path).cloned();
    if let Some((read_at, merged)) = known
        && read_at.elapsed() < LONGEST_WITHOUT_MERGED
    {
        return Ok(merged);
    }
    let merged = query(place, "MERGED", most, &[])?;
    let merged = merged.into_iter().filter(|one| !one.is_from_copy());
    let merged: Vec<DonePullRequest> = merged.map(GivenPullRequest::into_done).collect();
    kept().merged.insert(path, (Instant::now(), merged.clone()));
    Ok(merged)
}

/// The last changed first.
fn query(
    place: &Place,
    state: &str,
    most: usize,
    more: &[&str],
) -> Result<Vec<GivenPullRequest>, PullRequestError> {
    let most = most.to_string();
    let query = ["query", "--state", state, "--limit", &most];
    PROGRAM.understand(ask_about(place, &[&query, more].concat())?)
}

/// By number. One that can't be read is left out.
fn read_details(
    place: &Place,
    numbers: &[u64],
) -> Result<HashMap<u64, GivenPullRequest>, PullRequestError> {
    let mut found = HashMap::new();
    for numbers in numbers.chunks(MOST_AT_ONCE) {
        let numbers: Vec<String> = numbers.iter().map(u64::to_string).collect();
        let numbers = numbers.iter().map(String::as_str);
        let get: Vec<&str> = ["get"]
            .into_iter()
            .chain(numbers)
            .chain(["--statuses"])
            .collect();
        let answer = ask_about(place, &get)?;
        for page in read_batch(answer)? {
            found.insert(page.id, page);
        }
    }
    Ok(found)
}

/// With one number the answer is the pull request itself.
fn read_batch(answer: Value) -> Result<Vec<GivenPullRequest>, PullRequestError> {
    if answer.get("items").is_none() {
        return Ok(vec![PROGRAM.understand(answer)?]);
    }
    let batch: Batch = PROGRAM.understand(answer)?;
    Ok(batch
        .items
        .into_iter()
        .filter_map(|item| item.data)
        .collect())
}

fn ask_about(place: &Place, arguments: &[&str]) -> Result<Value, PullRequestError> {
    let repository = place.remote.path();
    let start = ["bitbucket", "pull-requests"];
    let end = ["--repo", &repository];
    ask(place, &[&start, arguments, &end].concat())
}

fn ask(place: &Place, arguments: &[&str]) -> Result<Value, PullRequestError> {
    let as_json = ["--output", "json", "--output-summary", "none"];
    let arguments = [arguments, &as_json].concat();
    let arguments: Vec<String> = arguments.into_iter().map(str::to_owned).collect();
    let finished = PROGRAM.ask(&place.folder, &arguments)?;
    read_answer(finished.is_success, &finished.answer, finished.reason)
}

/// It explains a mistake in the answer itself, and can still end well then.
fn read_answer(is_success: bool, answer: &[u8], reason: String) -> Result<Value, PullRequestError> {
    let answer: Value = match serde_json::from_slice(answer) {
        Ok(answer) => answer,
        Err(reason) if is_success => return Err(PROGRAM.not_understood(reason)),
        Err(_) => return Err(as_problem("", reason)),
    };
    if answer.get("ok") == Some(&Value::Bool(false)) {
        let Problem { error } = PROGRAM.understand(answer)?;
        if error.status_code == Some(401) {
            // Someone else can log in next.
            kept().me = None;
            return Err(PROGRAM.not_logged_in());
        }
        return Err(as_problem(&error.code.unwrap_or_default(), error.message));
    }
    if !is_success {
        return Err(as_problem("", reason));
    }
    // Some versions put everything in an envelope.
    let has_envelope = answer.get("apiVersion").is_some() || answer.get("ok").is_some();
    let data = answer.get("data").filter(|_| has_envelope);
    let answer = data.unwrap_or(&answer);
    // And a list as the host itself writes it.
    let values = answer.get("values").filter(|values| values.is_array());
    Ok(values.unwrap_or(answer).clone())
}

fn as_problem(code: &str, message: String) -> PullRequestError {
    let is_not_logged_in = code.contains("AUTH")
        || ["twg login", "twg setup"]
            .iter()
            .any(|command| message.contains(command));
    if is_not_logged_in {
        PROGRAM.not_logged_in()
    } else {
        PROGRAM.failed(message)
    }
}

/// Replies name the comment they answer, which can be a reply too.
fn put_together(comments: Vec<GivenComment>) -> Vec<HostDiscussion> {
    let answered: HashMap<u64, u64> = comments
        .iter()
        .filter_map(|comment| Some((comment.id, comment.parent.as_ref()?.id)))
        .collect();
    let find_first = |comment: &GivenComment| {
        let mut first = comment.id;
        // A circle would be a mistake of the host, but it may not keep us here forever.
        for _ in 0..answered.len() {
            match answered.get(&first) {
                Some(before) => first = *before,
                None => break,
            }
        }
        first
    };
    let mut comments: Vec<(u64, GivenComment)> = comments
        .into_iter()
        .map(|comment| (find_first(&comment), comment))
        .collect();
    comments.sort_by_key(|(first, comment)| (*first, comment.id));
    let discussions = comments.chunk_by(|(one, _), (other, _)| one == other);
    let discussions = discussions.map(|comments| {
        let first = &comments[0].1;
        let messages = comments.iter().map(|(_, comment)| comment);
        let messages = messages.filter(|comment| !comment.deleted.unwrap_or_default());
        HostDiscussion {
            place: first.inline.as_ref().map(HostPlace::from),
            is_resolved: first.resolution.is_some(),
            messages: messages.map(Message::from).collect(),
        }
    });
    discussions.collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Me {
    account_id: String,
}

#[derive(Deserialize)]
struct Problem {
    error: ProblemText,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProblemText {
    message: String,
    code: Option<String>,
    status_code: Option<u32>,
}

#[derive(Deserialize)]
struct Batch {
    items: Vec<BatchItem>,
}

#[derive(Deserialize)]
struct BatchItem {
    /// Null when it could not be read.
    data: Option<GivenPullRequest>,
}

#[derive(Deserialize)]
struct GivenPullRequest {
    id: u64,
    title: String,
    description: Option<String>,
    state: State,
    /// Null in older answers.
    draft: Option<bool>,
    /// Null for an account that is gone.
    author: Option<Account>,
    updated_on: String,
    source: End,
    destination: End,
    comment_count: Option<usize>,
    /// Null in a list.
    participants: Option<Vec<Participant>>,
    /// Null when they were not asked for.
    #[serde(rename = "_statuses")]
    statuses: Option<Vec<GivenCheck>>,
    links: Links,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
enum State {
    Open,
    Merged,
    Declined,
    Superseded,
}

#[derive(Deserialize)]
struct Account {
    account_id: Option<String>,
    display_name: Option<String>,
    nickname: Option<String>,
}

#[derive(Deserialize)]
struct End {
    branch: Branch,
    /// Null when it is gone.
    commit: Option<Commit>,
    repository: Option<Repository>,
}

#[derive(Deserialize)]
struct Branch {
    name: String,
}

#[derive(Deserialize)]
struct Commit {
    hash: String,
}

#[derive(Deserialize)]
struct Repository {
    full_name: String,
}

#[derive(Deserialize)]
struct Participant {
    user: Account,
    role: Option<String>,
    approved: bool,
    state: Option<String>,
}

#[derive(Deserialize)]
struct GivenCheck {
    name: Option<String>,
    key: Option<String>,
    state: String,
    url: Option<String>,
}

#[derive(Deserialize)]
struct Links {
    html: Link,
}

#[derive(Deserialize)]
struct Link {
    href: String,
}

#[derive(Deserialize)]
struct GivenComment {
    id: u64,
    parent: Option<Parent>,
    user: Option<Account>,
    content: Content,
    created_on: String,
    deleted: Option<bool>,
    inline: Option<Inline>,
    /// Null as long as nobody resolved it.
    resolution: Option<Value>,
    links: Links,
}

#[derive(Deserialize)]
struct Parent {
    id: u64,
}

#[derive(Deserialize)]
struct Content {
    raw: Option<String>,
}

#[derive(Deserialize)]
struct Inline {
    path: String,
    /// In the old version. Null for a line that is only in the new one.
    from: Option<usize>,
    /// In the new version.
    to: Option<usize>,
    start_from: Option<usize>,
    start_to: Option<usize>,
    /// The code changed since.
    outdated: Option<bool>,
}

impl GivenPullRequest {
    fn is_from_copy(&self) -> bool {
        let path = |end: &End| {
            end.repository
                .as_ref()
                .map(|it| it.full_name.to_lowercase())
        };
        let source = path(&self.source);
        source.is_none() || source != path(&self.destination)
    }

    fn changed_at(&self, now: SystemTime) -> SystemTime {
        read_moment(&self.updated_on).unwrap_or(now)
    }

    fn into_done(self) -> DonePullRequest {
        DonePullRequest {
            branch: self.source.branch.name,
            number: self.id,
            link: self.links.html.href,
            is_merged: self.state == State::Merged,
        }
    }

    /// When only the list could be read. It is read again the next time, and until then it is not hidden.
    fn into_listed_in_part(self, me: Option<&str>) -> ListedPullRequest {
        let mut listed = self.into_listed(me);
        listed.pull_request.read_at = SystemTime::UNIX_EPOCH;
        if listed.group == Group::Other {
            listed.group = Group::NeedsMyReview;
        }
        listed
    }

    /// `me` is the account of the user, when that is known.
    fn into_listed(self, me: Option<&str>) -> ListedPullRequest {
        let now = SystemTime::now();
        let is_me = |account: &Account| me.is_some() && account.account_id.as_deref() == me;
        let is_from_copy = self.is_from_copy();
        let is_mine = self.author.as_ref().is_some_and(is_me);
        let updated_at = self.changed_at(now);
        let participants = self.participants.unwrap_or_default();
        let wants_changes = |one: &Participant| one.state.as_deref() == Some("changes_requested");
        let needs_me = participants.iter().any(|one| {
            let is_reviewer = one.role.as_deref() == Some("REVIEWER") && is_me(&one.user);
            // Also after the user asked for changes: then the next look is theirs.
            is_reviewer && !one.approved
        });
        let who = |has_done: &dyn Fn(&Participant) -> bool| -> Vec<String> {
            let found = participants.iter().filter(|one| has_done(one));
            found.map(|one| name_of(Some(&one.user))).collect()
        };
        let approved_by = who(&|one| one.approved);
        let changes_wanted_by = who(&wants_changes);
        let statuses = self.statuses.iter().flatten();
        let pull_request = PullRequest {
            number: self.id,
            title: self.title,
            link: self.links.html.href,
            author: name_of(self.author.as_ref()),
            is_mine,
            stage: match self.state {
                State::Merged => Stage::Merged,
                State::Declined | State::Superseded => Stage::Closed,
                State::Open if self.draft.unwrap_or_default() => Stage::Draft,
                State::Open => Stage::Open,
            },
            // The host has no name of its own for a pull request in git.
            fetched_as: (!is_from_copy).then(|| format!("refs/heads/{}", self.source.branch.name)),
            branch: self.source.branch.name,
            is_from_copy,
            target: self.destination.branch.name,
            head_commit: self
                .source
                .commit
                .map(|commit| commit.hash)
                .unwrap_or_default(),
            checks: ChecksState::of(statuses.map(|check| read_state(&check.state))),
            is_approved: !approved_by.is_empty(),
            approved_by,
            changes_wanted_by,
            comments: CommentCount::All(self.comment_count.unwrap_or_default()),
            updated_at,
            read_at: now,
        };
        let group = if is_mine {
            Group::Mine
        } else if needs_me {
            Group::NeedsMyReview
        } else {
            Group::Other
        };
        ListedPullRequest {
            pull_request,
            group,
        }
    }
}

/// Empty when the account is gone.
fn name_of(account: Option<&Account>) -> String {
    let name = account.and_then(|it| it.display_name.as_ref().or(it.nickname.as_ref()));
    name.cloned().unwrap_or_default()
}

fn read_state(state: &str) -> ChecksState {
    match state {
        "FAILED" => ChecksState::Failed,
        "INPROGRESS" => ChecksState::Running,
        // Somebody stopped it, so it says nothing about the code.
        _ => ChecksState::Passed,
    }
}

impl From<&GivenCheck> for Check {
    fn from(given: &GivenCheck) -> Self {
        let name = given.name.as_ref().or(given.key.as_ref());
        Self {
            name: name.cloned().unwrap_or_default(),
            state: read_state(&given.state),
            link: given.url.clone(),
        }
    }
}

impl From<&Inline> for HostPlace {
    fn from(inline: &Inline) -> Self {
        let new = inline.to.map(|last| (Side::New, last, inline.start_to));
        let old = inline.from.map(|last| (Side::Old, last, inline.start_from));
        let line = new.or(old).filter(|_| !inline.outdated.unwrap_or_default());
        Self {
            path: inline.path.clone(),
            line: line.map(|(side, last, first)| HostLine {
                side,
                last,
                first: first.unwrap_or(last),
                code: None,
            }),
        }
    }
}

impl From<&GivenComment> for Message {
    fn from(comment: &GivenComment) -> Self {
        Self {
            author: name_of(comment.user.as_ref()),
            text: comment.content.raw.clone().unwrap_or_default(),
            link: comment.links.html.href.clone(),
            written_at: read_moment(&comment.created_on).unwrap_or(SystemTime::UNIX_EPOCH),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;
    use serde_json::json;

    use super::*;

    fn given<T: DeserializeOwned>(value: Value) -> T {
        serde_json::from_value(value).unwrap()
    }

    fn pull_request(more: Value) -> Value {
        let end = |branch: &str, commit: &str| {
            json!({
                "branch": { "name": branch }, "commit": { "hash": commit },
                "repository": { "full_name": "shop/web" }
            })
        };
        let mut one = json!({
            "type": "pullrequest", "id": 7, "title": "Add login", "description": "Why",
            "state": "OPEN", "draft": false,
            "author": { "display_name": "Kim", "account_id": "kim" },
            "created_on": "2026-01-02T10:00:00.000000+00:00",
            "updated_on": "2026-01-03T10:00:00.000000+00:00",
            "source": end("login", "111111111111"), "destination": end("main", "222222222222"),
            "merge_commit": null, "comment_count": 3, "task_count": 0,
            "links": { "html": { "href": "https://bitbucket.org/shop/web/pull-requests/7" } }
        });
        one.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        one
    }

    fn listed(more: Value, me: Option<&str>) -> ListedPullRequest {
        given::<GivenPullRequest>(pull_request(more)).into_listed(me)
    }

    fn reviewer(account: &str, approved: bool, state: Value) -> Value {
        json!({
            "user": { "display_name": account, "account_id": account },
            "role": "REVIEWER", "approved": approved, "state": state
        })
    }

    #[test]
    fn a_review_that_i_have_not_done_goes_first() {
        let group =
            |participants: Value, me| listed(json!({ "participants": participants }), me).group;
        let waiting = json!([reviewer("sam", false, Value::Null)]);

        assert_eq!(group(waiting.clone(), Some("sam")), Group::NeedsMyReview);
        assert_eq!(group(waiting.clone(), Some("kim")), Group::Mine);
        assert_eq!(group(waiting.clone(), Some("alex")), Group::Other);
        assert_eq!(group(waiting, None), Group::Other);
        let approved = json!([reviewer("sam", true, json!("approved"))]);
        assert_eq!(group(approved, Some("sam")), Group::Other);
        let refused = json!([reviewer("sam", false, json!("changes_requested"))]);
        assert_eq!(group(refused, Some("sam")), Group::NeedsMyReview);
        // Nobody knows who has to review it.
        let row = given::<GivenPullRequest>(pull_request(json!({})));
        let in_part = row.into_listed_in_part(Some("sam"));
        assert_eq!(in_part.group, Group::NeedsMyReview);
    }

    #[test]
    fn one_is_read_again_when_something_can_have_changed() {
        let now = SystemTime::now();
        let is_right = |state: &str, minutes: u64, comments: usize| {
            let checks = json!({ "_statuses": [{ "key": "ci", "state": state }] });
            let mut known = listed(checks, None).pull_request;
            known.read_at = now - Duration::from_secs(minutes * 60);
            let rows = [given(pull_request(json!({ "comment_count": comments })))];
            is_still_right(&known, &rows, now)
        };

        assert!(is_right("SUCCESSFUL", 29, 3));
        assert!(!is_right("SUCCESSFUL", 31, 3));
        assert!(!is_right("SUCCESSFUL", 1, 4));
        assert!(is_right("FAILED", 2, 3));
        assert!(!is_right("FAILED", 4, 3));
        assert!(!is_right("INPROGRESS", 0, 3));
    }

    #[test]
    fn one_tells_who_approved_it_and_how_its_checks_are() {
        let check =
            |state: &str| json!({ "key": "ci", "name": "Build", "state": state, "url": null });
        let one = listed(
            json!({
                "participants": [reviewer("sam", true, json!("approved"))],
                "_statuses": [check("SUCCESSFUL"), check("INPROGRESS")]
            }),
            None,
        )
        .pull_request;

        assert_eq!(one.approved_by, ["sam"]);
        assert!(one.is_approved);
        assert_eq!(one.checks, ChecksState::Running);
        assert_eq!(one.comments, CommentCount::All(3));
        assert_eq!(one.fetched_as.as_deref(), Some("refs/heads/login"));
        assert_eq!(
            listed(json!({}), None).pull_request.checks,
            ChecksState::Nothing
        );
    }

    #[test]
    fn a_branch_in_a_copy_can_not_be_fetched() {
        let copy = json!({ "source": {
            "branch": { "name": "login" }, "commit": null, "repository": null
        } });

        let one = listed(copy, None).pull_request;

        assert!(one.is_from_copy);
        assert_eq!(one.fetched_as, None);
    }

    #[test]
    fn one_and_several_have_another_shape() {
        let several = json!({
            "partial": true,
            "items": [
                { "input": "7", "ok": true, "data": pull_request(json!({})) },
                { "input": "8", "ok": false, "error": { "message": "gone" } }
            ]
        });
        let numbers = |answer| -> Vec<u64> {
            let read = read_batch(answer).unwrap();
            read.iter().map(|one| one.id).collect()
        };

        assert_eq!(numbers(several), [7]);
        assert_eq!(numbers(pull_request(json!({}))), [7]);
    }

    #[test]
    fn an_answer_is_found_in_its_envelope() {
        let read = |answer: Value| read_answer(true, answer.to_string().as_bytes(), String::new());

        for answer in [
            json!([1]),
            json!({ "apiVersion": "1", "command": "x", "data": [1], "meta": {} }),
            json!({ "ok": true, "data": { "values": [1] } }),
        ] {
            assert_eq!(read(answer).unwrap(), json!([1]));
        }
    }

    #[test]
    fn a_mistake_says_what_to_do() {
        let read = |is_success, answer: &str| {
            let error = read_answer(is_success, answer.as_bytes(), "stopped".to_owned());
            error.unwrap_err().to_string()
        };
        let not_logged_in = "twg is not logged in. Log in with `twg login; twg setup bitbucket`";

        // It can end well with a mistake in the answer.
        let refused = r#"{"ok": false, "error": {"message": "no", "statusCode": 401}}"#;
        assert_eq!(read(true, refused), not_logged_in);
        let refused = r#"{"ok": false, "error": {"message": "no", "code": "AUTH_INVALID"}}"#;
        assert_eq!(read(false, refused), not_logged_in);
        let limited = r#"{"ok": false, "error": {"message": "too many", "statusCode": 429}}"#;
        assert_eq!(read(false, limited), "twg failed: too many");
        assert_eq!(read(false, ""), "twg failed: stopped");
        let reason = "Run `twg setup bitbucket`".to_owned();
        let told = read_answer(false, b"", reason).unwrap_err().to_string();
        assert_eq!(told, not_logged_in);
        assert!(read(true, "hello").starts_with("twg answered something unexpected"));
    }

    #[test]
    fn replies_go_with_what_they_answer() {
        let comment = |id: u64, parent: Option<u64>, more: Value| {
            let mut one = json!({
                "id": id, "parent": parent.map(|id| json!({ "id": id })),
                "user": { "display_name": "Sam" }, "content": { "raw": format!("text {id}") },
                "created_on": "2026-01-03T10:00:00+00:00", "deleted": false, "inline": null,
                "resolution": null, "links": { "html": { "href": format!("https://a/{id}") } }
            });
            one.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            one
        };
        let line = json!({ "path": "a.js", "from": null, "to": 12, "start_to": 10 });
        let old = json!({ "path": "a.js", "from": 4, "to": null });
        let gone = json!({ "path": "a.js", "from": null, "to": 9, "outdated": true });
        let discussions = put_together(given(json!([
            comment(5, Some(3), json!({})),
            comment(
                1,
                None,
                json!({ "inline": line, "resolution": { "type": "resolved" } })
            ),
            comment(2, None, json!({ "inline": old })),
            comment(3, Some(1), json!({ "deleted": true })),
            comment(4, None, json!({ "inline": gone })),
            comment(6, None, json!({})),
        ])));

        let texts = |discussion: &HostDiscussion| -> Vec<String> {
            let messages = discussion.messages.iter();
            messages.map(|message| message.text.clone()).collect()
        };
        assert_eq!(discussions.len(), 4);
        assert_eq!(texts(&discussions[0]), ["text 1", "text 5"]);
        assert!(discussions[0].is_resolved && !discussions[1].is_resolved);
        let lines = |number: usize| {
            let line = discussions[number].place.as_ref()?.line.as_ref()?;
            Some((line.side, line.first, line.last))
        };
        assert_eq!(lines(0), Some((Side::New, 10, 12)));
        assert_eq!(lines(1), Some((Side::Old, 4, 4)));
        assert_eq!(lines(2), None);
        assert!(discussions[2].place.is_some() && discussions[3].place.is_none());
    }

    #[test]
    fn one_that_did_not_change_is_not_read_again() {
        let known = listed(json!({ "_statuses": [] }), None).pull_request;
        let now = SystemTime::now();
        let same: Vec<GivenPullRequest> = vec![given(pull_request(json!({})))];
        let newer = json!({ "updated_on": "2026-01-04T10:00:00+00:00" });
        let newer: Vec<GivenPullRequest> = vec![given(pull_request(newer))];
        let running = PullRequest {
            checks: ChecksState::Running,
            ..known.clone()
        };

        assert!(is_still_right(&known, &same, now));
        assert!(!is_still_right(&known, &newer, now));
        assert!(!is_still_right(&running, &same, now));
        assert!(!is_still_right(
            &known,
            &same,
            now + LONGEST_WITHOUT_READING
        ));
    }

    #[test]
    fn a_link_tells_the_repository_and_the_number() {
        let read = |link| Bitbucket.read_link(link);

        let expected = Some(("shop/web".to_owned(), 7));
        assert_eq!(
            read("https://bitbucket.org/shop/web/pull-requests/7/diff"),
            expected
        );
        assert_eq!(read("https://bitbucket.org/shop/web"), None);
        assert_eq!(read("https://example.com/shop/web/pull-requests/7"), None);
    }
}
