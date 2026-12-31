//! Where a repository is hosted, as its remotes say.

use std::path::{Path, PathBuf};

use crate::git::read_git;

/// The first one is where the pull requests of a copy usually are.
const FIRST_REMOTES: [&str; 2] = ["upstream", "origin"];

/// A repository on a host, and its folder on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Place {
    pub folder: PathBuf,
    pub remote: Remote,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Remote {
    /// As git calls it, such as `origin`.
    pub name: String,
    pub server: String,
    pub owner: String,
    pub repository: String,
}

impl Remote {
    pub fn path(&self) -> String {
        format!("{}/{}", self.owner, self.repository)
    }

    fn read(name: &str, address: &str) -> Option<Self> {
        let (server, path) = match address.split_once("://") {
            Some((_, rest)) => rest.split_once('/')?,
            // `git@server:owner/repository`, but not `C:\folder`.
            None => address.split_once(':').filter(|(it, _)| it.len() > 1)?,
        };
        let server = server.rsplit('@').next()?;
        let server = server.split(':').next()?.to_lowercase();
        let path = path.trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        let (owner, repository) = path.split_once('/')?;
        let is_understood = [owner, repository].into_iter().all(is_plain_name);
        (is_understood && is_plain_name(name)).then(|| Self {
            name: name.to_owned(),
            server,
            owner: owner.to_owned(),
            repository: repository.to_owned(),
        })
    }
}

/// These go to other programs, so nothing in them may look like an option.
fn is_plain_name(name: &str) -> bool {
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "-_.~".contains(letter);
    !name.is_empty() && !name.starts_with('-') && name.chars().all(is_plain)
}

/// Where to look first comes first.
pub(super) fn read_remotes(repository: &Path) -> Vec<Remote> {
    let asked = ["config", "--get-regexp", r"^remote\..*\.url$"];
    // Git fails when there is no remote at all.
    let listing = read_git(repository, &asked).unwrap_or_default();
    let remotes = listing.lines().filter_map(|line| {
        let (key, address) = line.split_once(' ')?;
        let name = key.strip_prefix("remote.")?.strip_suffix(".url")?;
        Remote::read(name, address)
    });
    let mut remotes: Vec<Remote> = remotes.collect();
    remotes.sort_by_key(|remote| {
        let mut first = FIRST_REMOTES.iter();
        first
            .position(|name| *name == remote.name)
            .unwrap_or(FIRST_REMOTES.len())
    });
    remotes
}

/// A name for git that can't be taken for something else.
pub(super) fn is_branch_name(name: &str) -> bool {
    let is_odd = |letter: char| letter.is_control() || r" ~^:?*[\".contains(letter);
    !name.is_empty()
        && !name.starts_with(['-', '/'])
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains(is_odd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_to_write_an_address_is_read() {
        for address in [
            "https://git.example.com/shop/web-app.git",
            "https://kim@git.example.com/shop/web-app",
            "git@git.example.com:shop/web-app.git",
            "ssh://git@Git.Example.com:7999/shop/web-app.git/",
        ] {
            let remote = Remote::read("origin", address).unwrap();
            assert_eq!(remote.server, "git.example.com", "{address}");
            assert_eq!(remote.path(), "shop/web-app", "{address}");
        }
    }

    #[test]
    fn what_is_no_repository_on_a_server_is_left_out() {
        for address in [
            r"C:\code\shop",
            "/home/kim/shop",
            "../shop",
            "https://git.example.com/shop",
            "https://git.example.com/group/shop/web",
            "https://git.example.com/--upload-pack=x/web",
        ] {
            assert_eq!(Remote::read("origin", address), None, "{address}");
        }
        assert_eq!(Remote::read("--all", "git@a.com:b/c"), None);
    }

    #[test]
    fn only_names_that_git_takes_as_a_branch_are_used() {
        assert!(is_branch_name("feat/12-login"));
        for name in ["", "-f", "a b", "a:refs/heads/main", "a..b", "a*", "/a"] {
            assert!(!is_branch_name(name), "{name}");
        }
    }
}
