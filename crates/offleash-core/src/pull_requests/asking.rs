//! Runs the program of a host, and reads its answer.

use std::path::Path;
use std::process::Stdio;

use serde::de::DeserializeOwned;

use crate::program::{Finished, ProgramError, find_program, hidden_command, take_all};
use crate::pull_requests::PullRequestError;

/// The program that has the login of the user.
pub(super) struct HostProgram {
    pub name: &'static str,
    /// The command to log in with.
    pub log_in: &'static str,
    pub environment: &'static [(&'static str, &'static str)],
    /// Of the user, that would give another answer than Offleash reads.
    pub removed_environment: &'static [&'static str],
}

impl HostProgram {
    pub fn ask(&self, folder: &Path, arguments: &[String]) -> Result<Finished, PullRequestError> {
        let program = find_program(self.name).ok_or(PullRequestError::NoProgram(self.name))?;
        let mut command = hidden_command(program);
        command
            .args(arguments)
            .current_dir(folder)
            .envs(self.environment.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in self.removed_environment {
            command.env_remove(name);
        }
        let running = command
            .spawn()
            .map_err(|reason| PullRequestError::NotStarted(self.name, reason))?;
        take_all(running).map_err(|error| match error {
            ProgramError::NotStarted(reason) => PullRequestError::NotStarted(self.name, reason),
            ProgramError::Failed(reason) => PullRequestError::Failed(self.name, reason),
            ProgramError::NoAnswer(seconds) => PullRequestError::NoAnswer(self.name, seconds),
        })
    }

    pub fn not_logged_in(&self) -> PullRequestError {
        PullRequestError::NotLoggedIn {
            program: self.name,
            log_in: self.log_in,
        }
    }

    pub fn failed(&self, reason: impl Into<String>) -> PullRequestError {
        PullRequestError::Failed(self.name, reason.into())
    }

    pub fn not_understood(&self, reason: impl ToString) -> PullRequestError {
        PullRequestError::NotUnderstood(self.name, reason.to_string())
    }

    pub fn understand<T: DeserializeOwned>(
        &self,
        answer: serde_json::Value,
    ) -> Result<T, PullRequestError> {
        serde_json::from_value(answer).map_err(|reason| self.not_understood(reason))
    }
}
