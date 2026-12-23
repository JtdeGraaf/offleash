//! Notices that a worktree is on another commit or branch, by reading git's own small files. Asking git would start a
//! program every time.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Where git keeps what a worktree is on.
pub(crate) struct GitFolder {
    /// Of this worktree alone.
    own: PathBuf,
    /// Shared by all worktrees of the repository.
    shared: PathBuf,
}

/// What a worktree and its base are on. Different after every commit, switch or fetch that matters.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Standing {
    head: Option<String>,
    branch: Option<String>,
    base: [Option<String>; 2],
    /// Git moves branches to one file now and then.
    packed_at: Option<SystemTime>,
}

impl GitFolder {
    pub(crate) fn find(root: &Path) -> Self {
        let own = root.join(".git");
        let own = match fs::read_to_string(&own) {
            Ok(link) => root.join(link.trim_end().trim_start_matches("gitdir: ")),
            Err(_) => own,
        };
        let shared = match read(&own.join("commondir")) {
            Some(shared) => own.join(shared),
            None => own.clone(),
        };
        Self { own, shared }
    }

    pub(crate) fn read_standing(&self, base: &str) -> Standing {
        let head = read(&self.own.join("HEAD"));
        let branch = head.as_deref().and_then(|head| head.strip_prefix("ref: "));
        Standing {
            branch: branch.and_then(|branch| read(&self.shared.join(branch))),
            base: ["refs/heads", "refs/remotes"]
                .map(|folder| read(&self.shared.join(folder).join(base))),
            packed_at: fs::metadata(self.shared.join("packed-refs"))
                .and_then(|file| file.modified())
                .ok(),
            head,
        }
    }
}

fn read(file: &Path) -> Option<String> {
    Some(fs::read_to_string(file).ok()?.trim_end().to_owned())
}
