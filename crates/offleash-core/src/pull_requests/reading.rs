//! The pull request of the code in a review, with what others said on it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use crate::comments::{About, CommentError, CommentPlace, CommentStore, Side, WorktreeKey};
use crate::database::DatabaseError;
use crate::discussions::{Discussion, Discussions, Message};
use crate::git::{GitError, find_commit, read_git, read_git_with_names};
use crate::pull_requests::place::Place;
use crate::pull_requests::setting_up::is_made_for;
use crate::pull_requests::{
    Check, ChecksState, HostDiscussion, HostLine, HostPlace, OpenedPullRequests, PullRequest,
    PullRequestError, PullRequestHost, find_host,
};
use crate::settings::Settings;

/// Text that tools hide for themselves.
static HIDDEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
static PICTURE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\(").unwrap());
static PICTURE_IN_HTML: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<img\b[^>]*>").unwrap());

/// The code that a review shows.
#[derive(Debug, Clone)]
pub struct Code {
    pub folder: PathBuf,
    /// Null when a commit is checked out.
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedPullRequest {
    pub pull_request: PullRequest,
    /// In Markdown, without pictures: those would be loaded from anywhere. Empty when there is none.
    pub description: String,
    pub failed_checks: Vec<Check>,
    /// It has commits that are not in the code of the review.
    pub has_newer_commits: bool,
    /// Offleash can get them, because nobody else works in this worktree.
    pub can_catch_up: bool,
    /// What others wrote since the last time it was read.
    pub new_messages: usize,
}

#[derive(Debug, Error)]
pub enum ReadingError {
    #[error(transparent)]
    Host(#[from] PullRequestError),
    #[error(transparent)]
    Database(#[from] DatabaseError),
    #[error(transparent)]
    Comments(#[from] CommentError),
}

/// Also saves what was said on it, for the comments of the review. Null when there is no pull request, or no host that
/// Offleash knows.
pub fn read_reviewed(
    code: &Code,
    has_read_before: bool,
    data_folder: &Path,
    settings: &Settings,
) -> Result<Option<ReviewedPullRequest>, ReadingError> {
    let Some((host, place)) = find_host(&code.folder, settings)? else {
        return Ok(None);
    };
    let Some(worktree) = WorktreeKey::find(&code.folder) else {
        return Ok(None);
    };
    let Some((place, number)) = find_number(host, place, code, &worktree, data_folder)? else {
        return Ok(None);
    };
    let page = host.read(&place, number)?;
    let pull_request = page.pull_request;
    let said = host.read_discussions(&place, number)?;
    let discussions = find_places(said, &place, &pull_request);
    let new_messages = save(&discussions, &worktree, code, has_read_before, data_folder)?;
    let failed = page.checks.into_iter();
    Ok(Some(ReviewedPullRequest {
        description: without_pictures(&clean(&page.description)),
        failed_checks: failed
            .filter(|check| check.state == ChecksState::Failed)
            .collect(),
        has_newer_commits: has_newer_commits(code, &pull_request),
        can_catch_up: is_made_for(code, number),
        new_messages,
        pull_request,
    }))
}

/// A worktree without a branch was made for a pull request, by Offleash or by an agent.
fn find_number(
    host: &dyn PullRequestHost,
    place: Place,
    code: &Code,
    worktree: &WorktreeKey,
    data_folder: &Path,
) -> Result<Option<(Place, u64)>, ReadingError> {
    if let Some(branch) = &code.branch {
        let number = host.find(&place, branch)?;
        return Ok(number.map(|number| (place, number)));
    }
    let opened = OpenedPullRequests::open(data_folder)?.link_of(worktree)?;
    let link = match opened {
        Some(link) => Some(link),
        None => CommentStore::open(data_folder)?.pull_request_of(worktree)?,
    };
    let found = link.and_then(|link| host.read_link(&link));
    // Another repository would give a pull request that only has the same number.
    let is_here = |path: &str| path.eq_ignore_ascii_case(&place.remote.path());
    let number = found
        .filter(|(path, _)| is_here(path))
        .map(|(_, number)| number);
    Ok(number.map(|number| (place, number)))
}

fn has_newer_commits(code: &Code, pull_request: &PullRequest) -> bool {
    let head = &pull_request.head_commit;
    let shown = match &code.branch {
        Some(branch) => find_commit(&code.folder, branch),
        None => find_commit(&code.folder, "HEAD"),
    };
    let Ok(shown) = shown else {
        return false;
    };
    if head.is_empty() || shown.starts_with(head.as_str()) {
        return false;
    }
    // The user can have commits that are not on the pull request yet. Git also fails when it never saw that commit.
    let is_inside = ["merge-base", "--is-ancestor", head, &shown];
    read_git(&code.folder, &is_inside).is_err()
}

/// Gives how many messages are new.
fn save(
    discussions: &[Discussion],
    worktree: &WorktreeKey,
    code: &Code,
    has_read_before: bool,
    data_folder: &Path,
) -> Result<usize, DatabaseError> {
    let mut store = Discussions::open(data_folder)?;
    let branch = code.branch.as_deref();
    let before = store.read(worktree, branch)?;
    if before == discussions {
        return Ok(0);
    }
    store.save(worktree, branch, discussions)?;
    if before.is_empty() && !has_read_before {
        return Ok(0);
    }
    let messages = |discussions: &[Discussion]| -> HashSet<String> {
        let messages = discussions.iter().flat_map(|one| &one.messages);
        messages.map(|message| message.link.clone()).collect()
    };
    let known = messages(&before);
    Ok(messages(discussions).difference(&known).count())
}

fn find_places(
    said: Vec<HostDiscussion>,
    place: &Place,
    pull_request: &PullRequest,
) -> Vec<Discussion> {
    let mut code = PullRequestCode::new(place, pull_request);
    let discussions = said.into_iter().filter_map(|one| {
        let messages = one.messages.into_iter().filter_map(clean_message);
        let messages: Vec<Message> = messages.collect();
        (!messages.is_empty()).then(|| Discussion {
            about: match one.place {
                None => About::Everything,
                Some(place) => code.find(place),
            },
            is_resolved: one.is_resolved,
            messages,
        })
    });
    discussions.collect()
}

/// Null when nothing is left of it.
fn clean_message(message: Message) -> Option<Message> {
    let text = without_pictures(&clean(&message.text));
    // The window opens the link in the browser.
    let is_shown = !text.is_empty() && message.link.starts_with("https://");
    is_shown.then_some(Message { text, ..message })
}

fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    HIDDEN.replace_all(&text, "").trim().to_owned()
}

/// Loading one would tell its server who looks at this, so there is a link instead.
fn without_pictures(text: &str) -> String {
    let text = PICTURE.replace_all(text, |found: &regex::Captures| {
        let about = if found[1].is_empty() {
            "…"
        } else {
            &found[1]
        };
        format!("[{about}](")
    });
    PICTURE_IN_HTML.replace_all(&text, "").into_owned()
}

/// The files of both versions, to find the text of a line that the host only gives the number of.
struct PullRequestCode<'a> {
    folder: &'a Path,
    head: &'a str,
    /// Where it left its target. Null when that is not on this PC.
    start: Option<String>,
    files: HashMap<(bool, String), Option<Vec<String>>>,
}

impl<'a> PullRequestCode<'a> {
    fn new(place: &'a Place, pull_request: &'a PullRequest) -> Self {
        let head = pull_request.head_commit.as_str();
        let target = format!("{}/{}", place.remote.name, pull_request.target);
        let start = find_commit(&place.folder, &target);
        let start =
            start.and_then(|target| read_git(&place.folder, &["merge-base", &target, head]));
        Self {
            folder: &place.folder,
            head,
            start: start.ok().map(|commit| commit.trim_end().to_owned()),
            files: HashMap::new(),
        }
    }

    /// The whole file when the line can't be found.
    fn find(&mut self, place: HostPlace) -> About {
        let HostPlace { path, line } = place;
        let Some(line) = line else {
            return About::File(path);
        };
        let HostLine {
            side,
            last,
            first,
            code,
        } = line;
        let Some(code) = code.or_else(|| self.read_line(side, &path, last)) else {
            return About::File(path);
        };
        About::Lines(CommentPlace {
            path,
            side,
            line: last,
            lines_above: last.saturating_sub(first),
            code,
        })
    }

    fn read_line(&mut self, side: Side, path: &str, line: usize) -> Option<String> {
        let is_new = side == Side::New;
        let file = (is_new, path.to_owned());
        if !self.files.contains_key(&file) {
            let commit = if is_new {
                Some(self.head)
            } else {
                self.start.as_deref()
            };
            let lines = commit.and_then(|commit| read_file(self.folder, commit, path).ok());
            self.files.insert(file.clone(), lines);
        }
        let lines = self.files[&file].as_ref()?;
        lines.get(line.checked_sub(1)?).cloned()
    }
}

fn read_file(folder: &Path, commit: &str, path: &str) -> Result<Vec<String>, GitError> {
    let text = read_git_with_names(folder, &["cat-file", "blob", &format!("{commit}:{path}")])?;
    Ok(text.lines().map(str::to_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_never_loads_a_picture() {
        let text = "Before <!-- bot: 1 -->\r\n![the page](https://a/1.png) ![](https://a/2.png)\n<IMG\nsrc='https://a'>x";

        assert_eq!(
            without_pictures(&clean(text)),
            "Before \n[the page](https://a/1.png) […](https://a/2.png)\nx"
        );
    }

    #[test]
    fn a_message_needs_words_and_a_safe_link() {
        let message = |text: &str, link: &str| Message {
            author: "kim".to_owned(),
            text: text.to_owned(),
            link: link.to_owned(),
            written_at: std::time::SystemTime::UNIX_EPOCH,
        };

        let kept = clean_message(message(" Why? <!-- id -->", "https://a/1")).unwrap();
        assert_eq!(kept.text, "Why?");
        let kept = clean_message(message("![x](https://a/1.png)", "https://a/1")).unwrap();
        assert_eq!(kept.text, "[x](https://a/1.png)");
        assert_eq!(clean_message(message("<!-- id -->", "https://a/1")), None);
        assert_eq!(clean_message(message("Why?", "file:///a")), None);
    }
}
