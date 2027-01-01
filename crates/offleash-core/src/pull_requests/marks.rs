//! What the user's agent says about pull requests. When one is ready to review is up to the user, who tells their agent.
//! Offleash only keeps the answer, and the pull request itself never changes.

use std::collections::HashMap;
use std::path::Path;
use std::time::SystemTime;

use rusqlite::params;
use thiserror::Error;

use crate::comments::{as_seconds, as_time};
use crate::database::{Database, DatabaseError, open_database, read_version};
use crate::pull_requests::PullRequest;

/// It has to fit on one line of the list.
const LONGEST_REASON: usize = 200;
/// Shorter ones could be of several commits.
const SHORTEST_COMMIT: usize = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub is_ready: bool,
    pub reason: String,
    /// The last commit of the pull request when the agent looked.
    pub head_commit: String,
    /// Its checks can have changed since.
    pub marked_at: SystemTime,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MarkProblem {
    #[error("{0} is not a link that starts with https://")]
    NoLink(String),
    #[error("{0} is not a commit. Copy it from the list of pull requests")]
    NoCommit(String),
    #[error("give a reason, so the user knows why {0} is not ready")]
    NoReason(String),
    #[error("the reason for {0} is longer than {LONGEST_REASON} letters")]
    ReasonTooLong(String),
}

pub fn check_mark(link: &str, mark: &Mark) -> Result<(), MarkProblem> {
    let link = || link.to_owned();
    let commit = &mark.head_commit;
    let is_commit =
        commit.len() >= SHORTEST_COMMIT && commit.chars().all(|letter| letter.is_ascii_hexdigit());
    if !link().starts_with("https://") {
        Err(MarkProblem::NoLink(link()))
    } else if !is_commit {
        Err(MarkProblem::NoCommit(commit.clone()))
    } else if !mark.is_ready && mark.reason.is_empty() {
        Err(MarkProblem::NoReason(link()))
    } else if mark.reason.chars().count() > LONGEST_REASON {
        Err(MarkProblem::ReasonTooLong(link()))
    } else {
        Ok(())
    }
}

impl Mark {
    /// Newer commits can change the answer, so the agent has to look again.
    pub fn is_about(&self, pull_request: &PullRequest) -> bool {
        let (marked, now) = (&self.head_commit, &pull_request.head_commit);
        // A host can give a shorter one in one place than in another.
        !now.is_empty() && (now.starts_with(marked) || marked.starts_with(now))
    }
}

/// By the link of the pull request.
pub type Marks = HashMap<String, Mark>;

pub struct PullRequestMarks(Database);

impl PullRequestMarks {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    /// Different after another process changed something.
    pub fn version(&self) -> Result<i64, DatabaseError> {
        read_version(&self.0)
    }

    pub fn read(&self) -> Result<Marks, DatabaseError> {
        let mut query = self.0.prepare(
            "SELECT link, is_ready, reason, head_commit, marked_at FROM pull_request_marks",
        )?;
        let marks = query.query_map([], |row| {
            let mark = Mark {
                is_ready: row.get(1)?,
                reason: row.get(2)?,
                head_commit: row.get(3)?,
                marked_at: as_time(row.get(4)?),
            };
            Ok((row.get(0)?, mark))
        })?;
        Ok(marks.collect::<Result<_, _>>()?)
    }

    /// All of them or none. Each takes the place of an earlier one.
    pub fn save(&mut self, marks: &[(String, Mark)]) -> Result<(), DatabaseError> {
        let transaction = self.0.transaction()?;
        for (link, mark) in marks {
            transaction.execute(
                "INSERT OR REPLACE INTO pull_request_marks (link, is_ready, reason, head_commit, marked_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    link,
                    mark.is_ready,
                    mark.reason,
                    mark.head_commit,
                    as_seconds(mark.marked_at)
                ],
            )?;
        }
        Ok(transaction.commit()?)
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    const LINK: &str = "https://a/7";

    fn mark(is_ready: bool, reason: &str, head_commit: &str) -> Mark {
        Mark {
            is_ready,
            reason: reason.to_owned(),
            head_commit: head_commit.to_owned(),
            marked_at: as_time(9),
        }
    }

    #[test]
    fn a_later_mark_takes_the_place_of_an_earlier_one() {
        let data = TempDir::new().unwrap();
        let mut marks = PullRequestMarks::open(data.path()).unwrap();
        let first = mark(false, "The build fails", "abcdef1");
        let later = mark(true, "", "abcdef2");
        let of = |link: &str, mark: &Mark| (link.to_owned(), mark.clone());

        marks
            .save(&[of(LINK, &first), of("https://a/8", &first)])
            .unwrap();
        marks.save(&[of(LINK, &later)]).unwrap();

        let expected = Marks::from([of(LINK, &later), of("https://a/8", &first)]);
        assert_eq!(marks.read().unwrap(), expected);
    }

    #[test]
    fn a_mark_needs_a_link_a_commit_and_a_reason_when_it_is_not_ready() {
        let check = |link: &str, mark: &Mark| check_mark(link, mark);
        assert_eq!(check(LINK, &mark(true, "", "abcdef1")), Ok(()));
        assert_eq!(
            check("file:///a", &mark(true, "", "abcdef1")),
            Err(MarkProblem::NoLink("file:///a".to_owned()))
        );
        assert_eq!(
            check(LINK, &mark(true, "", "main")),
            Err(MarkProblem::NoCommit("main".to_owned()))
        );
        assert_eq!(
            check(LINK, &mark(false, "", "abcdef1")),
            Err(MarkProblem::NoReason(LINK.to_owned()))
        );
        let long = "a".repeat(LONGEST_REASON + 1);
        assert_eq!(
            check(LINK, &mark(true, &long, "abcdef1")),
            Err(MarkProblem::ReasonTooLong(LINK.to_owned()))
        );
    }
}
