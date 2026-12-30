//! What Offleash tells an AI tool from outside. It never starts one itself.

use std::cmp::Reverse;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;
use serde_json::{Value, json};
use thiserror::Error;

use crate::comments::{
    About, Comment, CommentError, CommentStore, Exchange, NewAnswer, Side, WorktreeKey,
};
use crate::database::DatabaseError;
use crate::git::GitError;
use crate::groups::{Group, GroupKind};
use crate::inbox::{Worktree, read_branch};
use crate::sessions::{Activity, Sessions};

const SECONDS_PER_DAY: u64 = 24 * 60 * 60;
/// What the tool is called in Claude Code, after a part that depends on how the server was added.
const OPEN_REVIEW: &str = "offleash__open_review";
const NEW_COMMENTS: &str = include_str!("../agent-texts/new-comments.md");
const PULL_REQUEST_COMMENTS: &str = include_str!("../agent-texts/pull-request-comments.md");
const REQUESTS: &str = include_str!("../agent-texts/requests.md");

#[derive(Debug, Error)]
pub enum HookError {
    #[error("the hook got something else than the JSON it expects: {0}")]
    NotUnderstood(#[from] serde_json::Error),
    #[error(transparent)]
    Comments(#[from] CommentError),
    #[error("the session is gone: {0}")]
    SessionGone(#[source] io::Error),
}

impl From<DatabaseError> for HookError {
    fn from(error: DatabaseError) -> Self {
        Self::Comments(error.into())
    }
}

/// What Claude Code sends a hook, as far as it matters here.
#[derive(Deserialize)]
struct HookInput {
    session_id: String,
    cwd: PathBuf,
    hook_event_name: String,
    /// Only there for a subagent.
    agent_id: Option<String>,
    /// Only there after the session used tools.
    #[serde(default)]
    tool_calls: Vec<ToolCall>,
}

impl HookInput {
    /// Null for an event Offleash doesn't use.
    fn activity(&self) -> Option<Activity> {
        match self.hook_event_name.as_str() {
            "UserPromptSubmit" | "PostToolBatch" => Some(Activity::Working),
            "Stop" | "StopFailure" | "Interrupt" => Some(Activity::Stopped),
            "SessionEnd" => Some(Activity::Closed),
            _ => None,
        }
    }

    /// Claude Code ignores the answer to the other events, and the comments would be lost.
    fn can_take_comments(&self) -> bool {
        matches!(
            self.hook_event_name.as_str(),
            "UserPromptSubmit" | "PostToolBatch" | "Stop"
        )
    }
}

#[derive(Deserialize)]
struct ToolCall {
    tool_name: String,
    tool_input: Value,
}

impl ToolCall {
    /// The worktree it shows to the user, and what the session calls itself. Null for any other tool.
    fn opened_review(&self) -> Option<(WorktreeKey, Option<&str>)> {
        if !self.tool_name.ends_with(OPEN_REVIEW) {
            return None;
        }
        let folder = self.tool_input.get("folder")?.as_str()?;
        let name = self.tool_input.get("session_name").and_then(Value::as_str);
        Some((WorktreeKey::find(Path::new(folder))?, name))
    }
}

/// Answers a Claude Code hook with the new comments for this session, if there are any. `process` is the program the
/// session runs in. Comments only count as seen after `hand_over` worked.
pub fn answer_hook(
    input: &str,
    data_folder: &Path,
    longest_text: usize,
    process: Option<u32>,
    mut hand_over: impl FnMut(&str) -> io::Result<()>,
) -> Result<(), HookError> {
    let input: HookInput = serde_json::from_str(input)?;
    let mut sessions = Sessions::open(data_folder)?;
    for (worktree, name) in input.tool_calls.iter().filter_map(ToolCall::opened_review) {
        sessions.link(&input.session_id, name, &worktree)?;
    }
    // A subagent knows only its own task, so comments wait for the main conversation.
    if input.agent_id.is_some() {
        return Ok(());
    }
    let Some(activity) = input.activity() else {
        return Ok(());
    };
    sessions.record(&input.session_id, activity, process)?;
    if !input.can_take_comments() {
        return Ok(());
    }

    let mut store = CommentStore::open(data_folder)?;
    let worktrees = worktrees_for(&input, &sessions)?;
    let is_answered = hand_over_new(&mut store, &worktrees, longest_text, |text| {
        let output = json!({
            "hookSpecificOutput": {
                "hookEventName": input.hook_event_name,
                "additionalContext": text,
            }
        });
        hand_over(&output.to_string())
    })?;
    if is_answered {
        // Comments keep a session going that was about to stop. They are taken by now, so they go out even when this
        // can't be saved.
        let _ = sessions.record(&input.session_id, Activity::Working, process);
    }
    Ok(())
}

/// Every review this session opened, and the worktree it works in unless another session opened that one.
fn worktrees_for(
    input: &HookInput,
    sessions: &Sessions,
) -> Result<Vec<WorktreeKey>, DatabaseError> {
    let mut worktrees = sessions.worktrees_of(&input.session_id)?;
    if let Some(own) = WorktreeKey::find(&input.cwd)
        && sessions.session_of(&own)?.is_none()
    {
        worktrees.push(own);
    }
    Ok(worktrees)
}

/// What came of waiting for comments.
#[derive(Debug, PartialEq, Eq)]
pub enum Waited {
    HandedOver,
    /// The session opened no review or was closed, or a later wait of the same session took over.
    NotNeeded,
}

/// Waits until the user comments on a review this session opened, and hands the comments to `hand_over`. `pause` waits
/// a moment, and fails when the session is gone.
pub fn wait_for_comments(
    input: &str,
    data_folder: &Path,
    longest_text: usize,
    mut pause: impl FnMut() -> io::Result<()>,
    mut hand_over: impl FnMut(&str) -> io::Result<()>,
) -> Result<Waited, HookError> {
    let session = serde_json::from_str::<HookInput>(input)?.session_id;
    let sessions = Sessions::open(data_folder)?;
    if sessions.worktrees_of(&session)?.is_empty() {
        return Ok(Waited::NotNeeded);
    }
    let mut pause = || pause().map_err(HookError::SessionGone);
    let waiter = loop {
        match sessions.start_waiting(&session) {
            Err(error) if error.is_busy() => pause()?,
            started => break started?,
        }
    };
    let mut store = CommentStore::open(data_folder)?;
    let mut known_version = None;
    loop {
        let version = store.version()?;
        if known_version != Some(version) {
            let worktrees = sessions.worktrees_of(&session)?;
            if worktrees.is_empty() || !sessions.still_needs(&session, waiter)? {
                return Ok(Waited::NotNeeded);
            }
            match hand_over_new(&mut store, &worktrees, longest_text, &mut hand_over) {
                Ok(true) => {
                    // The comments are taken, so the session has to wake up even when this can't be saved.
                    let _ = sessions.stop_waiting(&session);
                    return Ok(Waited::HandedOver);
                }
                Ok(false) => known_version = Some(version),
                // Another program is writing, so look again after the pause.
                Err(HookError::Comments(CommentError::Database(error))) if error.is_busy() => {}
                Err(error) => return Err(error),
            }
        }
        pause()?;
    }
}

/// Every open comment on a worktree, for an AI tool that asks.
pub fn read_comments(
    data_folder: &Path,
    worktree: &WorktreeKey,
    session: Option<&str>,
) -> Result<Vec<Comment>, CommentError> {
    let mut store = CommentStore::open(data_folder)?;
    if makes_comments_seen(data_folder, worktree, session)? {
        store.take_unsent(worktree, <[_]>::len)?;
    }
    store.read_open(worktree)
}

/// An agent says what it did about a comment.
pub fn resolve_comment(
    data_folder: &Path,
    worktree: &WorktreeKey,
    session: Option<&str>,
    id: i64,
    answer: &NewAnswer,
) -> Result<(), CommentError> {
    let mut store = CommentStore::open(data_folder)?;
    let has_unseen_reply = store
        .read_unsent(worktree)?
        .iter()
        .any(|comment| comment.id == id && !comment.earlier.is_empty());
    // Otherwise the reply would count as handled, and never arrive. Only for the session that gets it.
    if has_unseen_reply && makes_comments_seen(data_folder, worktree, session)? {
        return Err(CommentError::UnseenReply(id));
    }
    store.resolve(worktree, id, answer)
}

/// When a session opened the review, only that one does, so it still hears about what another one read.
fn makes_comments_seen(
    data_folder: &Path,
    worktree: &WorktreeKey,
    session: Option<&str>,
) -> Result<bool, DatabaseError> {
    let opener = Sessions::open(data_folder)?.session_of(worktree)?;
    Ok(opener.is_none_or(|opener| Some(opener.id.as_str()) == session))
}

/// Hands over what the user said about the first of `worktrees` with new comments. The others follow the next time.
/// Comments that could not be handed over stay new.
fn hand_over_new(
    store: &mut CommentStore,
    worktrees: &[WorktreeKey],
    longest_text: usize,
    mut hand_over: impl FnMut(&str) -> io::Result<()>,
) -> Result<bool, HookError> {
    for worktree in worktrees {
        if store.read_unsent(worktree)?.is_empty() {
            continue;
        }
        // Before the comments are taken, because nobody else can write until that is done.
        let branch = read_branch(worktree.folder());
        let pull_request = store.pull_request_of(worktree)?;
        let describe = |comments: &[Comment], count: usize| {
            let link = pull_request.as_deref();
            let text = describe_new(&comments[..count], worktree, branch.as_deref(), link);
            match comments.len() - count {
                // They are posted together.
                left if left > 0 && link.is_some() => format!(
                    "{text}There are more comments: {left}. Read them with `get_comments` before you post anything.\n"
                ),
                _ => text,
            }
        };
        let mut handed_over = Ok(());
        let taken = store.take_unsent(worktree, |comments| {
            if comments.is_empty() {
                return 0;
            }
            // One very long comment still has to arrive some time.
            let count = (1..=comments.len())
                .take_while(|&count| describe(comments, count).len() <= longest_text)
                .count()
                .max(1);
            handed_over = hand_over(&describe(comments, count));
            if handed_over.is_ok() { count } else { 0 }
        })?;
        handed_over.map_err(HookError::SessionGone)?;
        if !taken.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn describe_new(
    comments: &[Comment],
    worktree: &WorktreeKey,
    branch: Option<&str>,
    pull_request: Option<&str>,
) -> String {
    let introduction = match pull_request {
        // It comes with the comments.
        Some(_) => "",
        None => NEW_COMMENTS,
    };
    format!(
        "{introduction}\nThe comments are about the worktree {}.\n\n{}",
        worktree.folder().display(),
        describe(comments, branch, pull_request)
    )
}

/// Comments as an AI tool reads them. `checked_out` is the branch it works on, null when it is on none.
/// `pull_request` is the page of someone else's, with what to do then.
pub fn describe(
    comments: &[Comment],
    checked_out: Option<&str>,
    pull_request: Option<&str>,
) -> String {
    let Some(link) = pull_request else {
        return describe_each(comments, checked_out, false);
    };
    let (requests, for_author): (Vec<Comment>, Vec<Comment>) =
        comments.iter().cloned().partition(|one| one.is_request);
    let mut text = String::new();
    if !for_author.is_empty() {
        let instructions = PULL_REQUEST_COMMENTS.replace("{link}", link);
        let comments = describe_each(&for_author, checked_out, true);
        text += &format!("{instructions}\n{comments}");
    }
    if !requests.is_empty() {
        let requests = describe_each(&requests, checked_out, false);
        text += &format!("{REQUESTS}\n{requests}");
    }
    text
}

/// `shows_commit` for a comment that is posted: a line is about one commit.
fn describe_each(comments: &[Comment], checked_out: Option<&str>, shows_commit: bool) -> String {
    let mut text = String::new();
    for comment in comments {
        let branch = match comment.branch.as_deref() {
            Some(branch) if checked_out != Some(branch) => {
                format!(" in branch {branch}, not the one checked out here")
            }
            _ => String::new(),
        };
        writeln!(
            text,
            "Comment {} on {}{branch}",
            comment.id,
            describe_place(&comment.about)
        )
        .expect("writing to a string never fails");
        if let Some(place) = comment.about.lines() {
            writeln!(text, "Code: {}", on_one_line(place.code.trim()))
                .expect("writing to a string never fails");
        }
        if let Some(place) = comment.about.page()
            && !place.element.is_empty()
        {
            writeln!(text, "Element: {}", on_one_line(&place.element))
                .expect("writing to a string never fails");
        }
        if shows_commit {
            writeln!(text, "Commit: {}", comment.commit).expect("writing to a string never fails");
        }
        for exchange in &comment.earlier {
            let Exchange {
                text: said, answer, ..
            } = exchange;
            writeln!(
                text,
                "The user said earlier: {said}\nThe answer was: {answer}"
            )
            .expect("writing to a string never fails");
        }
        write!(text, "The user says: {}\n\n", comment.text)
            .expect("writing to a string never fails");
    }
    text
}

fn describe_place(about: &About) -> String {
    match about {
        About::Everything => "all changes".to_owned(),
        About::File(path) => format!("the whole file {}", on_one_line(path)),
        About::Page(place) => {
            let version = match place.side {
                Side::Old => "as it was before the changes",
                Side::New => "as it is now",
            };
            let (page, width) = (on_one_line(&place.page), place.width);
            format!("the page {page} of the web app, {version}, {width} pixels wide")
        }
        About::Lines(place) => {
            let removed = match place.side {
                Side::Old => " (a removed line)",
                Side::New => "",
            };
            format!("{}{removed}", place.text_with(&on_one_line(&place.path)))
        }
    }
}

/// Names and code can come from someone else. A new line in them could make their words look like the user's.
pub(crate) fn on_one_line(text: &str) -> String {
    let starts_a_line =
        |character: char| character.is_control() || "\u{2028}\u{2029}".contains(character);
    let mut line = String::new();
    for character in text.chars() {
        match character {
            '\t' => line.push(character),
            _ if starts_a_line(character) => line.extend(character.escape_default()),
            _ => line.push(character),
        }
    }
    line
}

/// Worktrees as an AI tool reads them, the last changed one first.
pub fn describe_worktrees(
    mut worktrees: Vec<Worktree>,
    problems: &[(PathBuf, GitError)],
    search: &str,
    now: SystemTime,
) -> String {
    let search = search.to_lowercase();
    worktrees.sort_by_key(|worktree| Reverse(worktree.last_change));
    let mut text = String::new();
    for worktree in worktrees {
        let branch = worktree.branch.as_deref().unwrap_or("no branch");
        let days = worktree
            .last_change
            .and_then(|change| now.duration_since(change).ok())
            .map_or(0, |age| age.as_secs() / SECONDS_PER_DAY);
        // The branch has the ticket in it.
        let line = format!(
            "{} | {branch} | {} | changed {days} days ago\n",
            worktree.repository,
            worktree.path.display()
        );
        if line.to_lowercase().contains(&search) {
            text.push_str(&line);
        }
    }
    if text.is_empty() {
        text.push_str(
            "No worktree found. The user can add repositories in the inbox of Offleash.\n",
        );
    }
    for (repository, problem) in problems {
        writeln!(
            text,
            "{} could not be read: {problem}",
            repository.display()
        )
        .expect("writing to a string never fails");
    }
    text
}

/// Groups as an AI tool reads them, in the order the user reviews them.
pub fn describe_groups(groups: &[Group]) -> String {
    let mut text = String::new();
    for (position, group) in groups.iter().enumerate() {
        let kind = match group.kind {
            GroupKind::Settings => "settings",
            GroupKind::Arranged => "arranged by an AI tool",
            GroupKind::Code => "code",
            GroupKind::OtherTests => "tests without their code",
            GroupKind::Assets => "pictures and other files without text",
            GroupKind::Docs => "documentation",
            GroupKind::Translations => "translations",
            GroupKind::RepeatedEdit => "the same small edit in many files",
            GroupKind::NoCode => "only comments, imports or layout",
            GroupKind::Generated => "generated",
        };
        let title = on_one_line(&group.names.join(", "));
        let separator = if title.is_empty() { "" } else { " " };
        writeln!(text, "{}. {title}{separator}({kind})", position + 1)
            .expect("writing to a string never fails");
        for line in group.note.iter().chain(&group.paths) {
            writeln!(text, "   {}", on_one_line(line)).expect("writing to a string never fails");
        }
    }
    text
}
