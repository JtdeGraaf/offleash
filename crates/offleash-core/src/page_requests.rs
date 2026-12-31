//! How agents use the pages of a web app. Their tools run in another program, so they ask the window for it.

mod answers;
mod changes;
mod proposals;

use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{OptionalExtension as _, params};
use serde::{Deserialize, Serialize};

use crate::comments::WorktreeKey;
use crate::database::{Database, DatabaseError, open_database, read_version};
use crate::web_apps::acting::Action;
use crate::web_apps::looking::Looking;

pub use crate::page_requests::answers::{PageAnswer, SeenPage, WhyClosed};
pub use crate::page_requests::changes::{PageText, ToldText};

/// The agent doesn't wait any more then.
const LONGEST_USE: Duration = Duration::from_secs(120);
/// Another program can be writing.
const LONGEST_WAIT_TO_ANSWER: Duration = Duration::from_secs(10);
const PAUSE_BETWEEN_TRIES: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PageRequest {
    /// Tells what is on the pages, or how far the app is.
    Look(Looking),
    Open(WantedPages, Looking),
    Act(Versions, Action, Looking),
    TakePicture(WantedPicture),
    Close,
    /// Shows the user what an agent filled in.
    ShowProposal,
    /// The app in this folder of the repository.
    Test(String),
}

/// What is null stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WantedPages {
    /// Such as `/cart`.
    pub page: Option<String>,
    pub shown: Option<Versions>,
    /// In pixels. Zero is as wide as there is room for.
    pub width: Option<usize>,
    /// Whether what the user does in one version is done in the other one too.
    pub does_same: Option<bool>,
}

impl WantedPages {
    /// What this leaves out comes from the earlier one.
    pub fn or(self, earlier: Self) -> Self {
        Self {
            page: self.page.or(earlier.page),
            shown: self.shown.or(earlier.shown),
            width: self.width.or(earlier.width),
            does_same: self.does_same.or(earlier.does_same),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Versions {
    Both,
    Before,
    Now,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WantedPicture {
    /// Both are beside each other.
    pub versions: Versions,
    /// Also what is further down than the screen.
    pub is_whole: bool,
    /// What an agent calls one thing on the page, as in `Action`. Null for the page.
    pub of: Option<String>,
}

/// For an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub text: String,
    /// The file of a PNG.
    pub picture: Option<PathBuf>,
}

/// Where the requests wait, and the answers.
pub struct PageRequests(Database);

fn now() -> i64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.unwrap_or_default().as_secs() as i64
}

impl PageRequests {
    pub fn open(data_folder: &Path) -> Result<Self, DatabaseError> {
        Ok(Self(open_database(data_folder)?))
    }

    /// Gives back its number.
    pub fn ask(&self, worktree: &WorktreeKey, request: &PageRequest) -> Result<i64, DatabaseError> {
        let too_old = now() - LONGEST_USE.as_secs() as i64;
        self.0
            .execute("DELETE FROM page_requests WHERE asked_at < ?1", [too_old])?;
        let request = serde_json::to_string(request).expect("a request is plain data");
        self.0.execute(
            "INSERT INTO page_requests (worktree, request, asked_at) VALUES (?1, ?2, ?3)",
            params![worktree.as_str(), request, now()],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    /// For the window: what is new for this worktree, the oldest first. Only one review gets it.
    pub fn take(&self, worktree: &WorktreeKey) -> Result<Vec<(i64, PageRequest)>, DatabaseError> {
        let too_old = now() - LONGEST_USE.as_secs() as i64;
        let mut statement = self.0.prepare(
            "UPDATE page_requests SET is_taken = 1
             WHERE worktree = ?1 AND is_taken = 0 AND asked_at >= ?2 RETURNING id, request",
        )?;
        let taken = statement.query_map(params![worktree.as_str(), too_old], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut requests = Vec::new();
        for one in taken {
            let (id, request) = one?;
            // One of a newer Offleash can be unknown.
            if let Ok(request) = serde_json::from_str(&request) {
                requests.push((id, request));
            }
        }
        requests.sort_by_key(|(id, _)| *id);
        Ok(requests)
    }

    pub fn is_taken(&self, id: i64) -> Result<bool, DatabaseError> {
        let question = "SELECT is_taken FROM page_requests WHERE id = ?1";
        let is_taken = self.0.query_row(question, [id], |row| row.get(0));
        Ok(is_taken.optional()?.unwrap_or_default())
    }

    /// The agent would wait for nothing without it, so it is tried again while another program writes.
    pub fn answer(&self, id: i64, answer: &Answer) -> Result<(), DatabaseError> {
        let change = "UPDATE page_requests SET answer = ?2, picture = ?3 WHERE id = ?1";
        let picture = answer.picture.as_ref().map(|file| file.to_string_lossy());
        let until = Instant::now() + LONGEST_WAIT_TO_ANSWER;
        loop {
            let saved = self.0.execute(change, params![id, answer.text, picture]);
            match saved.map_err(DatabaseError::from) {
                Err(error) if error.is_busy() && Instant::now() < until => {
                    sleep(PAUSE_BETWEEN_TRIES);
                }
                saved => return saved.map(drop),
            }
        }
    }

    /// Null until there is one. The request is gone after it.
    pub fn take_answer(&self, id: i64) -> Result<Option<Answer>, DatabaseError> {
        // Reading first, because deleting keeps others from writing, and agents look here all the time.
        let question =
            "SELECT answer, picture FROM page_requests WHERE id = ?1 AND answer IS NOT NULL";
        let answer = self.0.query_row(question, [id], |row| {
            let picture: Option<String> = row.get(1)?;
            Ok(Answer {
                text: row.get(0)?,
                picture: picture.map(PathBuf::from),
            })
        });
        let answer = answer.optional()?;
        if answer.is_some() {
            self.forget(id)?;
        }
        Ok(answer)
    }

    /// When the agent stops waiting.
    pub fn forget(&self, id: i64) -> Result<(), DatabaseError> {
        self.0
            .execute("DELETE FROM page_requests WHERE id = ?1", [id])?;
        Ok(())
    }

    /// A number that changes when another program saved something.
    pub fn version(&self) -> Result<i64, DatabaseError> {
        read_version(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn worktree() -> (TempDir, WorktreeKey) {
        let folder = TempDir::new().unwrap();
        std::fs::create_dir(folder.path().join(".git")).unwrap();
        let key = WorktreeKey::find(folder.path()).unwrap();
        (folder, key)
    }

    #[test]
    fn the_review_of_the_worktree_answers_once() {
        let data = TempDir::new().unwrap();
        let ((_shop, shop), (_other, other)) = (worktree(), worktree());
        let agent = PageRequests::open(data.path()).unwrap();
        let window = PageRequests::open(data.path()).unwrap();
        let look = PageRequest::Look(Looking::default());
        let first = agent.ask(&shop, &look).unwrap();
        let click = Action::Click {
            on: "Country".to_owned(),
        };
        let click = PageRequest::Act(Versions::Now, click, Looking::default());
        let second = agent.ask(&shop, &click).unwrap();

        assert!(window.take(&other).unwrap().is_empty());
        assert!(!agent.is_taken(first).unwrap());
        let taken = window.take(&shop).unwrap();
        assert_eq!(taken, [(first, look), (second, click)]);
        assert!(window.take(&shop).unwrap().is_empty());
        assert!(agent.is_taken(first).unwrap());

        assert_eq!(agent.take_answer(first).unwrap(), None);
        let answer = Answer {
            text: "closed".to_owned(),
            picture: Some("shop.png".into()),
        };
        window.answer(first, &answer).unwrap();
        assert_eq!(agent.take_answer(first).unwrap(), Some(answer));
        assert_eq!(agent.take_answer(first).unwrap(), None);
    }

    #[test]
    fn a_request_that_nobody_took_gets_too_old() {
        let data = TempDir::new().unwrap();
        let (_folder, shop) = worktree();
        let requests = PageRequests::open(data.path()).unwrap();
        requests.ask(&shop, &PageRequest::Close).unwrap();
        requests
            .0
            .execute("UPDATE page_requests SET asked_at = asked_at - 500", [])
            .unwrap();

        assert!(requests.take(&shop).unwrap().is_empty());
    }
}
