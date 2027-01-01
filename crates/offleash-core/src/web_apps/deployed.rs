//! A version of a web app that runs somewhere already, such as in a shared test environment. Offleash only opens it.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::Path;

use regex::Regex;

use crate::comments::Side;
use crate::git::{GitError, read_git, run_git_with_input};
use crate::version::Compared;

/// In letters. Git makes them longer in a large repository.
const SHORTEST_COMMIT: usize = 7;
const WHOLE_COMMIT: usize = 40;
/// A page has many words, and each can be one.
const MOST_WORDS: usize = 500;

/// Where the browser finds one version of an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    /// As it is in the browser, without a page.
    pub address: String,
    /// What Offleash started for that address. Null when the app runs there already.
    pub server: Option<SocketAddr>,
}

impl Site {
    /// `page` is as in the settings, such as `/settings`.
    pub fn address_of(&self, page: &str) -> String {
        join(&self.address, page)
    }

    pub fn is_deployed(&self) -> bool {
        self.server.is_none()
    }
}

pub fn join(address: &str, page: &str) -> String {
    let page = page.trim_start_matches('/');
    format!("{}/{page}", address.trim_end_matches('/'))
}

/// Which commit a deployed app runs, beside the one that Offleash would run itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DeployedCommit {
    /// The app doesn't tell.
    #[default]
    Unknown,
    /// This repository doesn't have it, such as after a merge that was not fetched yet.
    NotHere(String),
    Known {
        commit: String,
        /// How many commits it has that the expected one doesn't have.
        newer: usize,
        /// The other way around.
        missing: usize,
    },
}

/// `said` is what the app answers at the page that has its commit.
pub fn find_deployed_commit(
    code: Compared,
    side: Side,
    said: &str,
) -> Result<DeployedCommit, GitError> {
    let words = find_words(said);
    let Some(commit) = find_known(code.root, &words)? else {
        let whole = words.into_iter().find(|word| word.len() == WHOLE_COMMIT);
        return Ok(whole.map_or(DeployedCommit::Unknown, DeployedCommit::NotHere));
    };
    let expected = match side {
        Side::Old => code.find_start()?,
        Side::New => Some(code.version.tip().to_owned()),
    };
    let Some(expected) = expected else {
        return Ok(DeployedCommit::Unknown);
    };
    let both = format!("{expected}...{commit}");
    let counts = read_git(code.root, &["rev-list", "--left-right", "--count", &both])?;
    let mut counts = counts.split_whitespace().map(str::parse);
    let (Some(Ok(missing)), Some(Ok(newer))) = (counts.next(), counts.next()) else {
        return Ok(DeployedCommit::Unknown);
    };
    Ok(DeployedCommit::Known {
        commit,
        newer,
        missing,
    })
}

/// Those that can be a commit, each once.
fn find_words(said: &str) -> Vec<String> {
    let commit = format!(r"\b[0-9a-f]{{{SHORTEST_COMMIT},{WHOLE_COMMIT}}}\b");
    let commit = Regex::new(&commit).expect("the pattern is right");
    let mut known = HashSet::new();
    let words = commit.find_iter(said).map(|word| word.as_str().to_owned());
    let words = words.filter(|word| known.insert(word.clone()));
    words.take(MOST_WORDS).collect()
}

/// The first one that is a commit of this repository, in full.
fn find_known(root: &Path, words: &[String]) -> Result<Option<String>, GitError> {
    if words.is_empty() {
        return Ok(None);
    }
    let asked: String = words.iter().map(|word| format!("{word}\n")).collect();
    let answer = run_git_with_input(root, &["cat-file", "--batch-check"], asked)?;
    let answer = String::from_utf8_lossy(&answer);
    // Such as `<commit> commit 230`.
    let mut found = answer.lines().filter_map(|line| line.split_once(' '));
    let found = found.find(|(_, about)| about.starts_with("commit "));
    Ok(found.map(|(commit, _)| commit.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_words_that_can_be_a_commit_are_looked_up() {
        let whole = "0123456789abcdef0123456789abcdef01234567";
        let said =
            format!(r#"{{"commit":"{whole}","short":"abc1234","is":"bad","again":"abc1234"}}"#);
        assert_eq!(find_words(&said), [whole, "abc1234"]);
        assert_eq!(find_words("xabc12345 ABC1234 abc123"), [""; 0]);
    }

    #[test]
    fn a_page_is_added_to_an_address_with_or_without_a_slash() {
        for address in ["https://test.shop/app", "https://test.shop/app/"] {
            assert_eq!(join(address, "/cart"), "https://test.shop/app/cart");
            assert_eq!(join(address, "cart"), "https://test.shop/app/cart");
        }
    }
}
