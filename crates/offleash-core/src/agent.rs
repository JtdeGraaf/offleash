//! What Offleash tells an AI tool from outside. It never starts or prompts one itself.

use std::cmp::Reverse;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::SystemTime;

use serde::Deserialize;
use serde_json::json;
use thiserror::Error;

use crate::comments::{Comment, CommentError, CommentStore, Exchange, Side, WorktreeKey};
use crate::git::GitError;
use crate::groups::{Group, GroupKind};
use crate::inbox::{Worktree, read_branch};

const SECONDS_PER_DAY: u64 = 24 * 60 * 60;
const NEW_COMMENTS: &str = include_str!("../agent-texts/new-comments.md");

#[derive(Debug, Error)]
pub enum HookError {
    #[error("the hook got something else than Claude Code's JSON: {0}")]
    NotUnderstood(#[from] serde_json::Error),
    #[error(transparent)]
    Comments(#[from] CommentError),
}

/// What Claude Code sends a hook, as far as it matters here.
#[derive(Deserialize)]
struct HookInput {
    cwd: PathBuf,
    hook_event_name: String,
    /// Only there for a subagent.
    agent_id: Option<String>,
}

/// The answer to a Claude Code hook: the new comments on the worktree it works in, if there are any.
pub fn answer_hook(
    input: &str,
    store: &mut CommentStore,
    longest_text: usize,
) -> Result<Option<String>, HookError> {
    let input: HookInput = serde_json::from_str(input)?;
    // A subagent knows only its own task, so comments wait for the main conversation.
    if input.agent_id.is_some() {
        return Ok(None);
    }
    let Some(worktree) = WorktreeKey::find(&input.cwd) else {
        return Ok(None);
    };
    let branch = read_branch(&input.cwd);
    let branch = branch.as_deref();
    // What doesn't fit goes along the next time.
    let comments = store.take_unsent(&worktree, |comments| {
        count_that_fit(comments, branch, longest_text)
    })?;
    if comments.is_empty() {
        return Ok(None);
    }

    let answer = json!({
        "hookSpecificOutput": {
            "hookEventName": input.hook_event_name,
            "additionalContext": format!("{NEW_COMMENTS}\n{}", describe(&comments, branch)),
        }
    });
    Ok(Some(answer.to_string()))
}

/// Comments as an AI tool reads them. `checked_out` is the branch it works on, null when it is on none.
pub fn describe(comments: &[Comment], checked_out: Option<&str>) -> String {
    let mut text = String::new();
    for comment in comments {
        let place = &comment.place;
        let removed = match place.side {
            Side::Old => " (a removed line)",
            Side::New => "",
        };
        let branch = match comment.branch.as_deref() {
            Some(branch) if checked_out != Some(branch) => {
                format!(" in branch {branch}, not the one checked out here")
            }
            _ => String::new(),
        };
        write!(
            text,
            "Comment {} on {}{removed}{branch}\nCode: {}\n",
            comment.id,
            place.text_with(&place.path),
            place.code.trim()
        )
        .expect("writing to a string never fails");
        for exchange in &comment.earlier {
            let Exchange { text: said, answer } = exchange;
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
            GroupKind::Docs => "documentation",
            GroupKind::Translations => "translations",
            GroupKind::RepeatedEdit => "the same small edit in many files",
            GroupKind::NoCode => "only comments, imports or layout",
            GroupKind::Generated => "generated",
        };
        let title = group.names.join(", ");
        let separator = if title.is_empty() { "" } else { " " };
        writeln!(text, "{}. {title}{separator}({kind})", position + 1)
            .expect("writing to a string never fails");
        for line in group.note.iter().chain(&group.paths) {
            writeln!(text, "   {line}").expect("writing to a string never fails");
        }
    }
    text
}

fn count_that_fit(comments: &[Comment], checked_out: Option<&str>, longest_text: usize) -> usize {
    let fitting = (1..=comments.len())
        .take_while(|&count| {
            let length = NEW_COMMENTS.len() + describe(&comments[..count], checked_out).len();
            length <= longest_text
        })
        .count();
    // One very long comment still has to arrive some time.
    fitting.max(1).min(comments.len())
}
