//! What a note looks for: a regular expression for one line, and the files it is about.

use std::path::Path;

use globset::GlobSet;
use regex::Regex;
use thiserror::Error;

use crate::git::GitError;
use crate::notes::CommentedCode;
use crate::search::{FoundLine, search_lines};
use crate::settings::make_file_patterns;
use crate::version::Version;

/// As the user or an agent wrote it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WrittenPattern {
    /// A regular expression. Empty when nobody made one yet, so the note finds nothing.
    pub code: String,
    /// Such as `*.java, web/**`. Empty for all files.
    pub files: String,
}

impl WrittenPattern {
    pub fn has_code(&self) -> bool {
        !self.code.trim().is_empty()
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PatternProblem {
    #[error("the pattern is empty")]
    Empty,
    #[error("the pattern fits every line, also an empty one")]
    FitsEverything,
    #[error("the pattern is not a regular expression that Offleash can read: {0}")]
    Code(String),
    #[error("the files are not a pattern that Offleash can read: {0}")]
    Files(String),
}

#[derive(Debug, Error)]
pub enum TryError {
    #[error(transparent)]
    Pattern(#[from] PatternProblem),
    #[error(transparent)]
    Git(#[from] GitError),
}

/// A pattern that can be looked for.
pub struct Finder {
    code: Regex,
    /// Null for all files.
    files: Option<GlobSet>,
}

impl Finder {
    pub fn new(pattern: &WrittenPattern) -> Result<Self, PatternProblem> {
        if pattern.code.trim().is_empty() {
            return Err(PatternProblem::Empty);
        }
        let code =
            Regex::new(&pattern.code).map_err(|error| PatternProblem::Code(error.to_string()))?;
        if code.is_match("") {
            return Err(PatternProblem::FitsEverything);
        }
        let files = split_files(&pattern.files);
        let files = (!files.is_empty()).then(|| make_file_patterns(&files));
        Ok(Self {
            code,
            files: files
                .transpose()
                .map_err(|error| PatternProblem::Files(error.to_string()))?,
        })
    }

    pub fn is_about(&self, path: &str) -> bool {
        self.files.as_ref().is_none_or(|files| files.is_match(path))
    }

    pub fn finds(&self, path: &str, line: &str) -> bool {
        self.is_about(path) && self.finds_in(line)
    }

    fn finds_in(&self, line: &str) -> bool {
        self.code.is_match(line.trim_end_matches(['\r', '\n']))
    }

    /// Also when the comment is about a whole file, which has no line to look at.
    pub fn finds_commented(&self, commented: &CommentedCode) -> bool {
        let lines = &commented.lines;
        self.is_about(&commented.path)
            && (lines.is_empty() || lines.iter().any(|line| self.finds_in(line)))
    }
}

/// A comma between braces, as in `*.{ts,tsx}`, is a part of the pattern.
fn split_files(files: &str) -> Vec<String> {
    let mut depth = 0_usize;
    let parts = files.split(|letter| {
        match letter {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        letter == ',' && depth == 0
    });
    let parts = parts.map(str::trim).filter(|part| !part.is_empty());
    parts.map(str::to_owned).collect()
}

/// What a pattern finds, for the user to decide about it.
#[derive(Debug, PartialEq, Eq)]
pub struct Tried {
    pub found: Vec<FoundLine>,
    /// There is more than what is in `found`.
    pub has_more: bool,
    /// It doesn't find the code that the comment was about.
    pub misses_comment: bool,
}

/// Looks through every file of a version. `commented` is null when it is not known.
pub fn try_pattern(
    pattern: &WrittenPattern,
    root: &Path,
    version: &Version,
    commented: Option<&CommentedCode>,
    most: usize,
) -> Result<Tried, TryError> {
    let finder = Finder::new(pattern)?;
    let mut found = search_lines(
        root,
        version,
        |path| finder.is_about(path),
        |line| finder.finds_in(line),
        most + 1,
    )?;
    let has_more = found.len() > most;
    found.truncate(most);
    Ok(Tried {
        found,
        has_more,
        misses_comment: commented.is_some_and(|code| !finder.finds_commented(code)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finder(code: &str, files: &str) -> Result<Finder, PatternProblem> {
        Finder::new(&WrittenPattern {
            code: code.to_owned(),
            files: files.to_owned(),
        })
    }

    #[test]
    fn a_pattern_is_about_its_files_and_one_line() {
        let dates = finder(r"\.format\(", "*.{ts,tsx}, api/**").unwrap();

        for (path, line, is_found) in [
            ("web/Cart.tsx", "date.format('d')\r\n", true),
            ("api/a/Cart.java", "  x.format(y)", true),
            ("web/Cart.java", "x.format(y)", false),
            ("web/Cart.ts", "format(y)", false),
        ] {
            assert_eq!(dates.finds(path, line), is_found, "{path}: {line}");
        }
        assert!(finder("var$", "").unwrap().finds("any/file", "var\r\n"));
    }

    #[test]
    fn a_pattern_that_can_not_work_is_refused() {
        let problem = |code, files| finder(code, files).err().unwrap();

        assert_eq!(problem(" ", ""), PatternProblem::Empty);
        assert_eq!(problem("a*", ""), PatternProblem::FitsEverything);
        assert!(matches!(problem("(", ""), PatternProblem::Code(_)));
        assert!(matches!(problem("a", "{*.ts"), PatternProblem::Files(_)));
    }
}
