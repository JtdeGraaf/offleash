//! What was said on a pull request before, such as by other reviewers. Only for the user to read, never work for an AI
//! tool.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rusqlite::{Row, TransactionBehavior, params};
use serde::Deserialize;
use thiserror::Error;

use crate::comments::{CommentPlace, Side, WorktreeKey, as_time, side_from, side_name};
use crate::database::{Database, DatabaseError, open_database};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discussion {
    pub about: About,
    pub is_resolved: bool,
    /// The first one started it. There is always one.
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    PullRequest,
    /// The path. Also for a line that is gone.
    File(String),
    Lines(CommentPlace),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub author: String,
    pub text: String,
    pub link: String,
    pub written_at: SystemTime,
}

impl Discussion {
    /// Also tells it apart from the others.
    pub fn link(&self) -> &str {
        &self.messages[0].link
    }
}

/// Why a file with discussions can't be used. Nothing is saved then.
#[derive(Debug, Error)]
pub enum DiscussionMistake {
    #[error("can't read {0}: {1}")]
    File(PathBuf, String),
    #[error("discussion {0} is not understood: {1}")]
    NotUnderstood(usize, String),
    #[error("discussion {0} has a line, so it needs a file, a side and the code of that line")]
    IncompleteLine(usize),
    #[error("discussion {0} has no messages")]
    NoMessages(usize),
    #[error("{1} in discussion {0} is not a link that starts with https://")]
    NotALink(usize, String),
}

/// One JSON object for each discussion, as an AI tool writes them down.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenDiscussion {
    file: Option<String>,
    side: Option<WrittenSide>,
    line: Option<usize>,
    first_line: Option<usize>,
    code: Option<String>,
    is_resolved: bool,
    messages: Vec<WrittenMessage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum WrittenSide {
    Old,
    New,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenMessage {
    author: String,
    text: String,
    link: String,
    /// In seconds since 1970.
    written_at: i64,
}

pub fn read_discussions(file: &Path) -> Result<Vec<Discussion>, DiscussionMistake> {
    let text = fs::read_to_string(file)
        .map_err(|error| DiscussionMistake::File(file.to_owned(), error.to_string()))?;
    let written = serde_json::Deserializer::from_str(&text).into_iter::<WrittenDiscussion>();
    (1..)
        .zip(written)
        .map(|(number, written)| {
            let written = written
                .map_err(|error| DiscussionMistake::NotUnderstood(number, error.to_string()))?;
            check(number, written)
        })
        .collect()
}

fn check(number: usize, written: WrittenDiscussion) -> Result<Discussion, DiscussionMistake> {
    let about = match (written.line, written.file, written.side, written.code) {
        (None, None, ..) => About::PullRequest,
        (None, Some(path), ..) => About::File(path),
        (Some(line), Some(path), Some(side), Some(code)) => About::Lines(CommentPlace {
            path,
            side: match side {
                WrittenSide::Old => Side::Old,
                WrittenSide::New => Side::New,
            },
            line,
            lines_above: line.saturating_sub(written.first_line.unwrap_or(line)),
            code,
        }),
        (Some(_), ..) => return Err(DiscussionMistake::IncompleteLine(number)),
    };
    if written.messages.is_empty() {
        return Err(DiscussionMistake::NoMessages(number));
    }
    // The window opens it in the browser.
    let is_link = |message: &&WrittenMessage| message.link.starts_with("https://");
    if let Some(wrong) = written.messages.iter().find(|message| !is_link(message)) {
        return Err(DiscussionMistake::NotALink(number, wrong.link.clone()));
    }
    let messages = written.messages.into_iter().map(|message| Message {
        author: message.author,
        text: message.text,
        link: message.link,
        written_at: as_time(message.written_at),
    });
    Ok(Discussion {
        about,
        is_resolved: written.is_resolved,
        messages: messages.collect(),
    })
}

/// The discussions of all worktrees, in the app's own data folder.
pub struct Discussions(Database);

impl Discussions {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    /// `branch` is null when a commit is checked out.
    pub fn read(
        &self,
        worktree: &WorktreeKey,
        branch: Option<&str>,
    ) -> Result<Vec<Discussion>, DatabaseError> {
        let mut statement = self.0.prepare(
            "SELECT id, path, side, line, lines_above, code, is_resolved, author, text, link, written_at
             FROM discussions JOIN discussion_messages ON discussion = id
             WHERE worktree = ?1 AND branch IS ?2
             ORDER BY id, position",
        )?;
        let mut rows = statement.query(params![worktree.as_str(), branch])?;
        let mut discussions: Vec<Discussion> = Vec::new();
        let mut last_id = None;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let message = read_message(row)?;
            match discussions.last_mut() {
                Some(discussion) if last_id == Some(id) => discussion.messages.push(message),
                _ => discussions.push(Discussion {
                    about: read_about(row)?,
                    is_resolved: row.get(6)?,
                    messages: vec![message],
                }),
            }
            last_id = Some(id);
        }
        Ok(discussions)
    }

    /// Takes the place of all earlier ones of this branch.
    pub fn save(
        &mut self,
        worktree: &WorktreeKey,
        branch: Option<&str>,
        discussions: &[Discussion],
    ) -> Result<(), DatabaseError> {
        let worktree = worktree.as_str();
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "DELETE FROM discussion_messages WHERE discussion IN
             (SELECT id FROM discussions WHERE worktree = ?1 AND branch IS ?2)",
            params![worktree, branch],
        )?;
        transaction.execute(
            "DELETE FROM discussions WHERE worktree = ?1 AND branch IS ?2",
            params![worktree, branch],
        )?;
        for discussion in discussions {
            let (path, place) = match &discussion.about {
                About::PullRequest => (None, None),
                About::File(path) => (Some(path), None),
                About::Lines(place) => (Some(&place.path), Some(place)),
            };
            transaction.execute(
                "INSERT INTO discussions
                 (worktree, branch, path, side, line, lines_above, code, is_resolved)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    worktree,
                    branch,
                    path,
                    place.map(|place| side_name(place.side)),
                    place.map(|place| place.line as i64),
                    place.map(|place| place.lines_above as i64),
                    place.map(|place| &place.code),
                    discussion.is_resolved,
                ],
            )?;
            let id = transaction.last_insert_rowid();
            for (position, message) in discussion.messages.iter().enumerate() {
                let written_at = message.written_at.duration_since(SystemTime::UNIX_EPOCH);
                transaction.execute(
                    "INSERT INTO discussion_messages
                     (discussion, position, author, text, link, written_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        id,
                        position as i64,
                        message.author,
                        message.text,
                        message.link,
                        written_at.map_or(0, |time| time.as_secs() as i64),
                    ],
                )?;
            }
        }
        transaction.commit()?;
        Ok(())
    }
}

fn read_about(row: &Row) -> rusqlite::Result<About> {
    let Some(path) = row.get(1)? else {
        return Ok(About::PullRequest);
    };
    let Some(line) = row.get::<_, Option<i64>>(3)? else {
        return Ok(About::File(path));
    };
    let lines_above: i64 = row.get(4)?;
    Ok(About::Lines(CommentPlace {
        path,
        side: side_from(&row.get::<_, String>(2)?),
        line: line as usize,
        lines_above: lines_above as usize,
        code: row.get(5)?,
    }))
}

fn read_message(row: &Row) -> rusqlite::Result<Message> {
    Ok(Message {
        author: row.get(7)?,
        text: row.get(8)?,
        link: row.get(9)?,
        written_at: as_time(row.get(10)?),
    })
}
