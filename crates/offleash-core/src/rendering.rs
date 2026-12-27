//! Pictures of files, made by other programs on this PC. They only get a copy, because many write next to what they open.

pub mod copies;
pub mod job;
pub mod programs;
pub mod renderer;

use thiserror::Error;

use crate::git::GitError;
use crate::rendering::copies::CopyError;

#[derive(Debug, Error)]
pub enum RenderingError {
    #[error("{0} was not found on this PC")]
    NotInstalled(String),
    #[error("there is no {0} in a folder above the file")]
    NoProject(String),
    #[error(transparent)]
    Copy(#[from] CopyError),
    #[error("{0} failed: {1}")]
    Failed(String, String),
    #[error("{0} was not ready after {1} seconds")]
    TooSlow(String, u64),
}

impl From<GitError> for RenderingError {
    fn from(error: GitError) -> Self {
        Self::Copy(error.into())
    }
}
