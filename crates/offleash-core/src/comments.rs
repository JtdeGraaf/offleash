use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, OptionalExtension as _, Row, TransactionBehavior, params};
use thiserror::Error;

use crate::database::{Database, DatabaseError, check_version, open_database, read_version};
use crate::platform::without_path_mark;

/// The comments no agent has seen yet.
const UNSENT: &str = "closed_at IS NULL AND handled_at IS NULL AND sent_at IS NULL AND NOT is_held";

#[derive(Debug, Error)]
pub enum CommentError {
    #[error(transparent)]
    Database(#[from] DatabaseError),
    #[error("there is no open comment {0} in this worktree")]
    NotFound(i64),
    #[error("an agent has seen comment {0} already")]
    AlreadySeen(i64),
    #[error(
        "the user replied to comment {0} and you have not read it yet. Read it with `get_comments` first"
    )]
    UnseenReply(i64),
}

impl From<rusqlite::Error> for CommentError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The code as it was, for a comment on a removed line.
    Old,
    New,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// All changes, or the whole pull request.
    Everything,
    /// The path.
    File(String),
    Lines(CommentPlace),
    /// A page of the web app, before or now.
    Page(PagePlace),
}

impl About {
    /// Null when it is not about a file.
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Everything | Self::Page(_) => None,
            Self::File(path) => Some(path),
            Self::Lines(place) => Some(&place.path),
        }
    }

    /// Null when it is not about a line.
    pub fn lines(&self) -> Option<&CommentPlace> {
        match self {
            Self::Everything | Self::File(_) | Self::Page(_) => None,
            Self::Lines(place) => Some(place),
        }
    }

    /// Null when it is not about a page.
    pub fn page(&self) -> Option<&PagePlace> {
        match self {
            Self::Everything | Self::File(_) | Self::Lines(_) => None,
            Self::Page(place) => Some(place),
        }
    }
}

/// What a comment on a running web app is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagePlace {
    /// Such as `/account`.
    pub page: String,
    /// Before or after the changes.
    pub side: Side,
    /// How wide the page was, because it can look different at another width.
    pub width: usize,
    /// What the user clicked on, such as `<button id="buy">Buy`. Empty for the page itself.
    pub element: String,
}

/// Exactly which line a comment is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentPlace {
    pub path: String,
    pub side: Side,
    /// The last one, for a comment on several lines.
    pub line: usize,
    /// How many lines above it belong to it as well.
    pub lines_above: usize,
    /// The text of that line, to find it back after edits.
    pub code: String,
}

impl CommentPlace {
    /// The path with the line, or with the first and the last one.
    pub fn text_with(&self, path: &str) -> String {
        let Self { line, .. } = self;
        match line.saturating_sub(self.lines_above).max(1) {
            first if first < *line => format!("{path}:{first}-{line}"),
            _ => format!("{path}:{line}"),
        }
    }
}

/// Whether the comments of worktree `?1` are held, whatever the user chose.
const IS_FOR_PULL_REQUEST: &str = "EXISTS (SELECT 1 FROM pull_request_reviews WHERE worktree = ?1)";

/// What the user writes.
pub struct NewComment<'a> {
    /// The last commit in the code it is written on.
    pub commit: &'a str,
    /// Null when a commit is checked out.
    pub branch: Option<&'a str>,
    pub about: &'a About,
    pub text: &'a str,
    /// Agents don't get it until the user sends it.
    pub is_held: bool,
}

/// What the user wrote and what an agent answered, before the user replied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    pub text: String,
    pub answer: String,
    /// The lines the agent changed for it.
    pub places: Vec<CommentPlace>,
}

/// What an agent says about a comment.
pub struct NewAnswer<'a> {
    pub text: &'a str,
    /// The agent did not do it or doubts it, so the user has to decide.
    pub needs_user: bool,
    /// The lines it changed for it.
    pub places: &'a [CommentPlace],
}

impl<'a> NewAnswer<'a> {
    pub fn new(text: &'a str, needs_user: bool) -> Self {
        Self {
            text,
            needs_user,
            places: &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: i64,
    /// The last commit in the code it was written on.
    pub commit: String,
    /// The branch it is about. Null when a commit was checked out, or when an older Offleash saved it.
    pub branch: Option<String>,
    pub about: About,
    /// Oldest first.
    pub earlier: Vec<Exchange>,
    /// The last thing the user wrote.
    pub text: String,
    /// Agents don't get it until the user sends it.
    pub is_held: bool,
    /// Asked with a button, so it is for an agent and not for the author of a pull request.
    pub is_request: bool,
    /// The number of the comment that it is about. Null when it is about none, or when it is no request.
    pub asks_about: Option<i64>,
    pub written_at: SystemTime,
    /// When an agent saw it.
    pub sent_at: Option<SystemTime>,
    pub handled_at: Option<SystemTime>,
    /// What an agent says it did about it. Null while the comment is open.
    pub answer: Option<String>,
    /// The lines the agent changed for that answer.
    pub places: Vec<CommentPlace>,
    /// The agent did not do it or doubts it, so the user has to decide.
    pub needs_user: bool,
    /// The user is finished with it.
    pub is_closed: bool,
}

impl Comment {
    /// Until an agent sees it.
    pub fn can_be_edited(&self) -> bool {
        !self.is_closed && self.sent_at.is_none() && self.handled_at.is_none()
    }
}

/// Where an answer is among those of its review: the ones that ask for a decision come first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct AnswerOrder(WaitsForUser, i64);

impl AnswerOrder {
    pub fn of(comment: &Comment) -> Self {
        let waits = if comment.needs_user {
            WaitsForUser::ForDecision
        } else {
            WaitsForUser::ForReading
        };
        Self(waits, comment.id)
    }
}

#[derive(Clone, Copy)]
struct Request {
    asks_about: Option<i64>,
}

/// The next question or answer the user is not finished with. `after` is null to begin with the first.
pub fn find_next_answer(comments: &[Comment], after: Option<AnswerOrder>) -> Option<i64> {
    let answered = comments
        .iter()
        .filter(|comment| !comment.is_closed && comment.handled_at.is_some())
        .map(AnswerOrder::of);
    let next = answered
        .filter(|order| after.is_none_or(|after| *order > after))
        .min()?;
    Some(next.1)
}

/// The comments on one worktree the user is not finished with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommentCounts {
    /// Not sent yet.
    pub held: usize,
    pub waiting: usize,
    pub answered: usize,
    /// How many of the answers ask for a decision.
    pub needs_user: usize,
}

/// How much the user is waited for. The most comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WaitsForUser {
    ForDecision,
    ForReading,
    No,
}

impl CommentCounts {
    pub fn waits_for_user(&self) -> WaitsForUser {
        if self.needs_user > 0 {
            return WaitsForUser::ForDecision;
        }
        if self.answered > 0 {
            return WaitsForUser::ForReading;
        }
        WaitsForUser::No
    }

    /// Of two worktrees.
    pub fn and(self, other: Self) -> Self {
        Self {
            held: self.held + other.held,
            waiting: self.waiting + other.waiting,
            answered: self.answered + other.answered,
            needs_user: self.needs_user + other.needs_user,
        }
    }

    /// Also for the comments that are not sent yet.
    pub fn needs_user_now(&self) -> bool {
        self.waits_for_user() != WaitsForUser::No || self.held > 0
    }

    pub fn of<'a>(comments: impl IntoIterator<Item = &'a Comment>) -> Self {
        let mut counts = Self::default();
        for comment in comments.into_iter().filter(|comment| !comment.is_closed) {
            if comment.handled_at.is_some() {
                counts.answered += 1;
                counts.needs_user += usize::from(comment.needs_user);
            } else if comment.is_held {
                counts.held += 1;
            } else {
                counts.waiting += 1;
            }
        }
        counts
    }
}

/// A worktree as comments know it: the same for every way to write its path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WorktreeKey(String);

impl WorktreeKey {
    pub(crate) fn from_saved(path: String) -> Self {
        Self(path)
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// As the user knows it.
    pub fn folder(&self) -> &Path {
        Path::new(without_path_mark(&self.0))
    }

    /// The worktree that `folder` is in. Null outside a worktree.
    pub fn find(folder: &Path) -> Option<Self> {
        let folder = fs::canonicalize(folder).ok()?;
        let root = folder
            .ancestors()
            .find(|folder| folder.join(".git").exists())?;
        Some(Self(root.to_string_lossy().into_owned()))
    }
}

/// The comments of all worktrees, in the app's own data folder.
pub struct CommentStore(Database);

impl CommentStore {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    /// The worktree has someone else's pull request. From now on every comment is held until the user sends them all.
    pub fn start_pull_request_review(
        &mut self,
        worktree: &WorktreeKey,
        link: &str,
    ) -> Result<(), CommentError> {
        self.change_pull_request(worktree, Some(link))
    }

    /// The user says the work is their own after all. What an agent has not seen stays held.
    pub fn end_pull_request_review(&mut self, worktree: &WorktreeKey) -> Result<(), CommentError> {
        self.change_pull_request(worktree, None)
    }

    fn change_pull_request(
        &mut self,
        worktree: &WorktreeKey,
        link: Option<&str>,
    ) -> Result<(), CommentError> {
        check_version(&self.0)?;
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Opening it again doesn't take back what the user just sent.
        if read_pull_request(&transaction, worktree)?.is_some() != link.is_some() {
            transaction.execute(
                &format!(
                    "UPDATE comments SET is_held = 1
                     WHERE worktree = ?1 AND NOT is_request AND {UNSENT}"
                ),
                [&worktree.0],
            )?;
        }
        match link {
            Some(link) => transaction.execute(
                "INSERT OR REPLACE INTO pull_request_reviews (worktree, link) VALUES (?1, ?2)",
                [&worktree.0, link],
            )?,
            None => transaction.execute(
                "DELETE FROM pull_request_reviews WHERE worktree = ?1",
                [&worktree.0],
            )?,
        };
        transaction.commit()?;
        Ok(())
    }

    /// The page of someone else's pull request. Null for the user's own work.
    pub fn pull_request_of(&self, worktree: &WorktreeKey) -> Result<Option<String>, CommentError> {
        Ok(read_pull_request(&self.0, worktree)?)
    }

    /// Every worktree with someone else's pull request.
    pub fn read_pull_request_reviews(&self) -> Result<HashSet<WorktreeKey>, CommentError> {
        let worktrees = self
            .0
            .prepare("SELECT worktree FROM pull_request_reviews")?
            .query_map([], |row| row.get(0).map(WorktreeKey))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(worktrees)
    }

    /// Gives back its number.
    pub fn add(&self, worktree: &WorktreeKey, comment: &NewComment) -> Result<i64, CommentError> {
        self.insert(worktree, comment, None)
    }

    /// What the user asks an agent with a button. Also in a review of someone else's pull request the agent gets it at
    /// once, because it is not for the author. `asks_about` is null when it is not about a comment.
    pub fn add_request(
        &self,
        worktree: &WorktreeKey,
        request: &NewComment,
        asks_about: Option<i64>,
    ) -> Result<i64, CommentError> {
        self.insert(worktree, request, Some(Request { asks_about }))
    }

    fn insert(
        &self,
        worktree: &WorktreeKey,
        comment: &NewComment,
        request: Option<Request>,
    ) -> Result<i64, CommentError> {
        let about = comment.about;
        let lines = about.lines();
        let page = about.page();
        let side = lines.map(|place| place.side);
        let side = side.or(page.map(|place| place.side));
        let code = lines.map(|place| &place.code);
        let code = code.or(page.map(|place| &place.element));
        let connection = self.to_change()?;
        connection.execute(
            &format!(
                "INSERT INTO comments (worktree, commit_id, path, side, line, code, text, created_at,
                                       branch, is_held, lines_above, about, page, page_width,
                                       is_request, asks_about)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
                         ?10 OR (NOT ?15 AND {IS_FOR_PULL_REQUEST}), ?11, ?12, ?13, ?14, ?15,
                         ?16)"
            ),
            params![
                worktree.0,
                comment.commit,
                about.path().unwrap_or_default(),
                side_name(side.unwrap_or(Side::New)),
                lines.map_or(0, |place| place.line as i64),
                code.map_or("", String::as_str),
                comment.text,
                seconds_now(),
                comment.branch,
                comment.is_held,
                lines.map_or(0, |place| place.lines_above as i64),
                about_name(about),
                page.map(|place| &place.page),
                page.map(|place| place.width as i64),
                request.is_some(),
                request.and_then(|request| request.asks_about),
            ],
        )?;
        Ok(connection.last_insert_rowid())
    }

    /// Everything the user has not closed, oldest first.
    pub fn read(&self, worktree: &WorktreeKey) -> Result<Vec<Comment>, CommentError> {
        self.select(worktree, "closed_at IS NULL")
    }

    /// Everything, also what the user closed, oldest first.
    pub fn read_all(&self, worktree: &WorktreeKey) -> Result<Vec<Comment>, CommentError> {
        self.select(worktree, "TRUE")
    }

    pub fn count_by_worktree(&self) -> Result<HashMap<WorktreeKey, CommentCounts>, CommentError> {
        let counts = self
            .0
            .prepare(
                "SELECT worktree, sum(is_held), sum(handled_at IS NULL AND NOT is_held),
                        sum(handled_at IS NOT NULL), sum(handled_at IS NOT NULL AND needs_user)
                 FROM comments WHERE closed_at IS NULL GROUP BY worktree",
            )?
            .query_map([], |row| {
                let count = |column| row.get::<_, i64>(column).map(|count| count as usize);
                let counts = CommentCounts {
                    held: count(1)?,
                    waiting: count(2)?,
                    answered: count(3)?,
                    needs_user: count(4)?,
                };
                Ok((WorktreeKey(row.get(0)?), counts))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(counts)
    }

    /// What an agent still has to do.
    pub fn read_open(&self, worktree: &WorktreeKey) -> Result<Vec<Comment>, CommentError> {
        self.select(
            worktree,
            "closed_at IS NULL AND handled_at IS NULL AND NOT is_held",
        )
    }

    pub(crate) fn read_unsent(&self, worktree: &WorktreeKey) -> Result<Vec<Comment>, CommentError> {
        self.select(worktree, UNSENT)
    }

    /// Open comments no agent has seen yet, which count as seen from now on. `take` says how many of them.
    pub fn take_unsent(
        &mut self,
        worktree: &WorktreeKey,
        take: impl FnOnce(&[Comment]) -> usize,
    ) -> Result<Vec<Comment>, CommentError> {
        check_version(&self.0)?;
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut comments = select(&transaction, worktree, UNSENT)?;
        comments.truncate(take(&comments));
        for comment in &comments {
            transaction.execute(
                "UPDATE comments SET sent_at = ?2 WHERE id = ?1",
                params![comment.id, seconds_now()],
            )?;
        }
        transaction.commit()?;
        Ok(comments)
    }

    /// The user says it in other words, as long as no agent has seen it.
    pub fn edit(&self, id: i64, text: &str) -> Result<(), CommentError> {
        let count = self.to_change()?.execute(
            "UPDATE comments SET text = ?2
             WHERE id = ?1 AND closed_at IS NULL AND handled_at IS NULL AND sent_at IS NULL",
            params![id, text],
        )?;
        if count == 0 {
            return Err(CommentError::AlreadySeen(id));
        }
        Ok(())
    }

    /// An agent says it is done and what it did, or that the user has to decide.
    pub fn resolve(
        &mut self,
        worktree: &WorktreeKey,
        id: i64,
        answer: &NewAnswer,
    ) -> Result<(), CommentError> {
        check_version(&self.0)?;
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count = transaction.execute(
            "UPDATE comments SET handled_at = ?3, sent_at = coalesce(sent_at, ?3), answer = ?4,
                                 needs_user = ?5
             WHERE id = ?1 AND worktree = ?2 AND closed_at IS NULL AND handled_at IS NULL
                   AND NOT is_held",
            params![
                id,
                worktree.0,
                seconds_now(),
                answer.text,
                answer.needs_user
            ],
        )?;
        if count == 0 {
            return Err(CommentError::NotFound(id));
        }
        for (position, place) in answer.places.iter().enumerate() {
            transaction.execute(
                "INSERT INTO answer_places (comment, answer, position, path, line, code)
                 SELECT ?1, count(*), ?2, ?3, ?4, ?5 FROM exchanges WHERE comment = ?1",
                params![
                    id,
                    position as i64,
                    place.path,
                    place.line as i64,
                    place.code
                ],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// The user has more to say after the answer, so an agent gets the comment again.
    pub fn reply(&mut self, id: i64, text: &str, is_held: bool) -> Result<(), CommentError> {
        check_version(&self.0)?;
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count = transaction.execute(
            "INSERT INTO exchanges (comment, text, answer)
             SELECT id, text, answer FROM comments WHERE id = ?1 AND answer IS NOT NULL",
            [id],
        )?;
        if count == 0 {
            return Err(CommentError::NotFound(id));
        }
        transaction.execute(
            "UPDATE comments SET text = ?2, answer = NULL, needs_user = 0, sent_at = NULL,
                                 handled_at = NULL, closed_at = NULL,
                                 is_held = ?3 OR (
                                     NOT is_request
                                     AND worktree IN (SELECT worktree FROM pull_request_reviews)
                                 )
             WHERE id = ?1",
            params![id, text, is_held],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// From now on agents get everything the user held back.
    pub fn send_held(&self, worktree: &WorktreeKey) -> Result<(), CommentError> {
        self.to_change()?.execute(
            "UPDATE comments SET is_held = 0 WHERE worktree = ?1",
            [&worktree.0],
        )?;
        Ok(())
    }

    /// The user is finished with it. It stays in the database.
    pub fn close(&self, id: i64) -> Result<(), CommentError> {
        self.to_change()?.execute(
            "UPDATE comments SET closed_at = ?2 WHERE id = ?1",
            params![id, seconds_now()],
        )?;
        Ok(())
    }

    pub fn undo_close(&self, id: i64) -> Result<(), CommentError> {
        self.to_change()?
            .execute("UPDATE comments SET closed_at = NULL WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn move_to_line(&self, id: i64, line: usize) -> Result<(), CommentError> {
        self.to_change()?.execute(
            "UPDATE comments SET line = ?2 WHERE id = ?1",
            params![id, line as i64],
        )?;
        Ok(())
    }

    /// A number that changes when an AI tool saved something.
    pub fn version(&self) -> Result<i64, DatabaseError> {
        read_version(&self.0)
    }

    fn to_change(&self) -> Result<&Connection, DatabaseError> {
        check_version(&self.0)?;
        Ok(&self.0)
    }

    fn select(
        &self,
        worktree: &WorktreeKey,
        condition: &str,
    ) -> Result<Vec<Comment>, CommentError> {
        Ok(select(&self.0, worktree, condition)?)
    }
}

fn read_pull_request(
    connection: &Connection,
    worktree: &WorktreeKey,
) -> rusqlite::Result<Option<String>> {
    connection
        .query_row(
            "SELECT link FROM pull_request_reviews WHERE worktree = ?1",
            [&worktree.0],
            |row| row.get(0),
        )
        .optional()
}

fn select(
    connection: &Connection,
    worktree: &WorktreeKey,
    condition: &str,
) -> rusqlite::Result<Vec<Comment>> {
    let mut comments: Vec<Comment> = connection
        .prepare(&format!(
            "SELECT id, path, side, line, code, text, created_at, sent_at, handled_at,
                    answer, commit_id, closed_at IS NOT NULL, branch, is_held, lines_above,
                    needs_user, about, page, page_width, is_request,
                    asks_about
             FROM comments WHERE worktree = ?1 AND {condition} ORDER BY id"
        ))?
        .query_map([&worktree.0], read_comment)?
        .collect::<rusqlite::Result<_>>()?;
    let mut read_earlier =
        connection.prepare("SELECT text, answer FROM exchanges WHERE comment = ?1 ORDER BY id")?;
    let mut read_places = connection.prepare(
        "SELECT answer, path, line, code FROM answer_places WHERE comment = ?1 ORDER BY position",
    )?;
    for comment in &mut comments {
        let earlier = read_earlier.query_map([comment.id], |row| {
            Ok(Exchange {
                text: row.get(0)?,
                answer: row.get(1)?,
                places: Vec::new(),
            })
        })?;
        comment.earlier = earlier.collect::<rusqlite::Result<_>>()?;
        let mut places = read_places.query([comment.id])?;
        while let Some(row) = places.next()? {
            let answer: i64 = row.get(0)?;
            let place = read_answer_place(row)?;
            match comment.earlier.get_mut(answer as usize) {
                Some(exchange) => exchange.places.push(place),
                None => comment.places.push(place),
            }
        }
    }
    Ok(comments)
}

fn read_answer_place(row: &Row) -> rusqlite::Result<CommentPlace> {
    let line: i64 = row.get(2)?;
    Ok(CommentPlace {
        path: row.get(1)?,
        side: Side::New,
        line: line as usize,
        lines_above: 0,
        code: row.get(3)?,
    })
}

fn about_name(about: &About) -> &'static str {
    match about {
        // The table has no other names. Its page tells the difference.
        About::Everything | About::Page(_) => "everything",
        About::File(_) => "file",
        About::Lines(_) => "lines",
    }
}

fn read_about(row: &Row) -> rusqlite::Result<About> {
    let side = side_from(&row.get::<_, String>(2)?);
    if let Some(page) = row.get(17)? {
        let width: i64 = row.get(18)?;
        return Ok(About::Page(PagePlace {
            page,
            side,
            width: width as usize,
            element: row.get(4)?,
        }));
    }
    let name: String = row.get(16)?;
    match name.as_str() {
        "everything" => return Ok(About::Everything),
        "file" => return Ok(About::File(row.get(1)?)),
        _ => {}
    }
    let line: i64 = row.get(3)?;
    let lines_above: i64 = row.get(14)?;
    Ok(About::Lines(CommentPlace {
        path: row.get(1)?,
        side,
        line: line as usize,
        lines_above: lines_above as usize,
        code: row.get(4)?,
    }))
}

fn read_comment(row: &Row) -> rusqlite::Result<Comment> {
    Ok(Comment {
        id: row.get(0)?,
        about: read_about(row)?,
        // Read after the comments themselves.
        earlier: Vec::new(),
        places: Vec::new(),
        text: row.get(5)?,
        is_held: row.get(13)?,
        is_request: row.get(19)?,
        asks_about: row.get(20)?,
        written_at: as_time(row.get(6)?),
        sent_at: row.get::<_, Option<i64>>(7)?.map(as_time),
        handled_at: row.get::<_, Option<i64>>(8)?.map(as_time),
        answer: row.get(9)?,
        needs_user: row.get(15)?,
        commit: row.get(10)?,
        is_closed: row.get(11)?,
        branch: row.get(12)?,
    })
}

pub(crate) fn side_name(side: Side) -> &'static str {
    match side {
        Side::Old => "old",
        Side::New => "new",
    }
}

pub(crate) fn side_from(name: &str) -> Side {
    if name == side_name(Side::Old) {
        Side::Old
    } else {
        Side::New
    }
}

pub(crate) fn as_time(seconds: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds.unsigned_abs())
}

pub(crate) fn seconds_now() -> i64 {
    as_seconds(SystemTime::now())
}

pub(crate) fn as_seconds(time: SystemTime) -> i64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}
