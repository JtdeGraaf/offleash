//! What Offleash tells an AI tool from outside. It never starts or prompts one itself.

use std::fmt::Write as _;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::json;
use thiserror::Error;

use crate::comments::{Comment, CommentError, CommentStore, Side, WorktreeKey};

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
    // What doesn't fit goes along the next time.
    let comments =
        store.take_unsent(&worktree, |comments| count_that_fit(comments, longest_text))?;
    if comments.is_empty() {
        return Ok(None);
    }

    let answer = json!({
        "hookSpecificOutput": {
            "hookEventName": input.hook_event_name,
            "additionalContext": format!("{NEW_COMMENTS}\n{}", describe(&comments)),
        }
    });
    Ok(Some(answer.to_string()))
}

/// Comments as an AI tool reads them.
pub fn describe(comments: &[Comment]) -> String {
    let mut text = String::new();
    for comment in comments {
        let place = &comment.place;
        let removed = match place.side {
            Side::Old => " (a removed line)",
            Side::New => "",
        };
        write!(
            text,
            "Comment {} on {}:{}{removed}\nCode: {}\nThe user says: {}\n\n",
            comment.id,
            place.path,
            place.line,
            place.code.trim(),
            comment.text
        )
        .expect("writing to a string never fails");
    }
    text
}

fn count_that_fit(comments: &[Comment], longest_text: usize) -> usize {
    let fitting = (1..=comments.len())
        .take_while(|&count| {
            let length = NEW_COMMENTS.len() + describe(&comments[..count]).len();
            length <= longest_text
        })
        .count();
    // One very long comment still has to arrive some time.
    fitting.max(1).min(comments.len())
}
