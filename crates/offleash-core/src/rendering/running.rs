//! Runs one of the programs in the settings, and tells why it failed.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::platform::Family;
use crate::program::{ProgramError, hidden_command, take_answer_within};
use crate::rendering::RenderingError;

/// What is filled in for a program, such as `{picture}`.
pub type Values = Vec<(&'static str, String)>;

pub fn fill_in(text: &str, values: &Values) -> String {
    let mut filled = text.to_owned();
    for (name, value) in values {
        filled = filled.replace(name, value);
    }
    filled
}

pub fn make_command(
    program: &Path,
    arguments: &[String],
    environment: &BTreeMap<String, String>,
    values: &Values,
) -> Command {
    let mut command = hidden_command(program);
    let filled = |(name, text): (_, &String)| (name, fill_in(text, values));
    command
        .args(arguments.iter().map(|text| fill_in(text, values)))
        .envs(environment.iter().map(filled))
        .stdin(Stdio::null());
    command
}

/// What the program says. `name` is what the user calls it.
pub fn run(name: &str, mut command: Command, longest: Duration) -> Result<String, RenderingError> {
    // Godot and many others only start another program, which has to stop too when it takes too long.
    let (running, _family) = Family::start(command.stdout(Stdio::piped()).stderr(Stdio::piped()))
        .map_err(|error| failed(name, &error.to_string()))?;
    match take_answer_within(running, longest) {
        Ok(said) => Ok(String::from_utf8_lossy(&said).into_owned()),
        Err(ProgramError::NoAnswer(seconds)) => {
            Err(RenderingError::TooSlow(name.to_owned(), seconds))
        }
        Err(ProgramError::NotStarted(error)) => Err(failed(name, &error.to_string())),
        Err(ProgramError::Failed(reason)) => Err(failed(name, &reason)),
    }
}

/// Programs say a lot. The last error tells why they stopped, and otherwise the last line.
pub fn failed(name: &str, said: &str) -> RenderingError {
    let mut lines = said.lines().rev().filter(|line| !line.trim().is_empty());
    let last = lines.clone().next();
    let error = lines.find(|line| line.to_lowercase().contains("error"));
    let reason = error.or(last).unwrap_or_default().trim().to_owned();
    RenderingError::Failed(name.to_owned(), reason)
}
