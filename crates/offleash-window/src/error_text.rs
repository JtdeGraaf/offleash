use offleash_core::comments::CommentError;
use offleash_core::database::DatabaseError;
use offleash_core::editor::EditorError;
use offleash_core::git::GitError;
use offleash_core::look::LookError;
use offleash_core::next_review::NextReviewError;
use offleash_core::notes::{PatternProblem, SharingError, TryError};
use offleash_core::pull_requests::{PullRequestError, ReadingError, SetUpError};
use offleash_core::rendering::RenderingError;
use offleash_core::running::RunningError;
use offleash_core::running::copies::CopyError;
use offleash_core::settings::SettingsError;
use offleash_core::trust::TrustError;
use offleash_core::updates::UpdateError;
use offleash_core::window::WindowError;
use rust_i18n::t;

/// How the user reads an error, in their language. The messages in the core are for AI tools and the terminal.
pub trait ErrorText {
    fn text(&self) -> String;
}

impl ErrorText for GitError {
    fn text(&self) -> String {
        match self {
            Self::NotStarted(reason) => t!("error.git_not_started", reason = reason),
            Self::Failed(reason) => t!("error.git_failed", reason = reason),
            Self::NoAnswer(seconds) => t!("error.git_no_answer", seconds = seconds),
            Self::NotUtf8 => t!("error.git_not_utf8"),
            Self::NotUnderstood(answer) => t!("error.git_not_understood", answer = answer),
            Self::NotFound(name) => t!("error.branch_not_found", name = name),
            Self::NotAWorktree(folder) => {
                t!("error.not_a_worktree", folder = folder.display())
            }
        }
        .to_string()
    }
}

impl ErrorText for LookError {
    fn text(&self) -> String {
        match self {
            Self::Git(error) => error.text(),
            Self::Settings(error) => error.text(),
            Self::Database(error) => error.text(),
        }
    }
}

impl ErrorText for PullRequestError {
    fn text(&self) -> String {
        match self {
            Self::NoProgram(program) => t!("error.host_no_program", program = program),
            Self::NotLoggedIn { program, log_in } => {
                t!(
                    "error.host_not_logged_in",
                    program = program,
                    log_in = log_in
                )
            }
            Self::NotStarted(program, reason) => {
                t!("error.host_not_started", program = program, reason = reason)
            }
            Self::Failed(program, reason) => {
                t!("error.host_failed", program = program, reason = reason)
            }
            Self::NoAnswer(program, seconds) => {
                t!("error.host_no_answer", program = program, seconds = seconds)
            }
            Self::NotUnderstood(program, reason) => {
                t!(
                    "error.host_not_understood",
                    program = program,
                    reason = reason
                )
            }
            Self::UnknownHost(name) => t!("error.host_unknown", name = name),
        }
        .to_string()
    }
}

impl ErrorText for ReadingError {
    fn text(&self) -> String {
        match self {
            Self::Host(error) => error.text(),
            Self::Database(error) => error.text(),
            Self::Comments(error) => error.text(),
        }
    }
}

impl ErrorText for SetUpError {
    fn text(&self) -> String {
        match self {
            Self::Git(error) => return error.text(),
            Self::Host(error) => return error.text(),
            Self::Database(error) => return error.text(),
            Self::Comments(error) => return error.text(),
            Self::NoHost => t!("pull_requests.no_host"),
            Self::InCopy(branch) => t!("error.branch_in_copy", branch = branch),
            Self::OddName(name) => t!("error.odd_branch_name", name = name),
            Self::FolderTaken(folder) => t!("error.folder_taken", folder = folder.display()),
            Self::OwnCommits(folder) => {
                t!("error.pull_request_has_commits", folder = folder.display())
            }
            Self::Unfinished(folder) => {
                t!("error.pull_request_unfinished", folder = folder.display())
            }
            Self::NotCommitted(folder) => {
                t!("error.pull_request_has_edits", folder = folder.display())
            }
        }
        .to_string()
    }
}

impl ErrorText for SettingsError {
    fn text(&self) -> String {
        match self {
            Self::NoDataFolder => t!("error.no_data_folder"),
            Self::File(path, reason) => {
                t!(
                    "error.settings_file",
                    path = path.display(),
                    reason = reason
                )
            }
            Self::Invalid(path, reason) => {
                t!(
                    "error.settings_invalid",
                    path = path.display(),
                    reason = reason
                )
            }
        }
        .to_string()
    }
}

impl ErrorText for DatabaseError {
    fn text(&self) -> String {
        match self {
            Self::Folder(reason) => t!("error.data_folder", reason = reason),
            Self::Sqlite(reason) => t!("error.database", reason = reason),
            Self::TooNew => t!("error.database_too_new"),
        }
        .to_string()
    }
}

impl ErrorText for EditorError {
    fn text(&self) -> String {
        match self {
            Self::ProgramNotFound(program) => t!("error.no_editor", program = program),
            Self::NoFile(path) => t!("error.no_file", path = path.display()),
            Self::NotStarted(reason) => t!("error.editor_not_started", reason = reason),
        }
        .to_string()
    }
}

impl ErrorText for CommentError {
    fn text(&self) -> String {
        match self {
            Self::Database(error) => error.text(),
            // Only an agent answers comments, so the last one is never about something the user did.
            Self::NotFound(id) | Self::UnseenReply(id) => {
                t!("error.comment_not_found", id = id).to_string()
            }
            Self::AlreadySeen(_) => t!("error.comment_already_seen").to_string(),
        }
    }
}

impl ErrorText for PatternProblem {
    fn text(&self) -> String {
        match self {
            Self::Empty => t!("error.pattern_empty"),
            Self::FitsEverything => t!("error.pattern_fits_everything"),
            Self::Code(reason) => t!("error.pattern", reason = reason),
            Self::Files(reason) => t!("error.pattern_files", reason = reason),
        }
        .to_string()
    }
}

impl ErrorText for SharingError {
    fn text(&self) -> String {
        match self {
            Self::File(reason) => t!("error.notes_file", reason = reason),
            Self::NotNotes(reason) => t!("error.not_notes", reason = reason),
            Self::TooNew => t!("error.notes_too_new"),
            Self::NoText => t!("error.note_without_text"),
            Self::Pattern { text, problem } => {
                t!(
                    "error.pattern_of_note",
                    text = text,
                    reason = problem.text()
                )
            }
        }
        .to_string()
    }
}

impl ErrorText for TryError {
    fn text(&self) -> String {
        match self {
            Self::Pattern(problem) => problem.text(),
            Self::Git(error) => error.text(),
        }
    }
}

impl ErrorText for NextReviewError {
    fn text(&self) -> String {
        match self {
            Self::Settings(error) => error.text(),
            Self::Comments(error) => error.text(),
        }
    }
}

impl ErrorText for TrustError {
    fn text(&self) -> String {
        match self {
            Self::Git(error) => error.text(),
            Self::Comments(error) => error.text(),
        }
    }
}

impl ErrorText for CopyError {
    fn text(&self) -> String {
        match self {
            Self::Git(error) => error.text(),
            Self::File(reason) => t!("error.not_copied", reason = reason).to_string(),
            Self::TooLarge(size) => t!("error.copy_too_large", size = size / 1_000_000).to_string(),
        }
    }
}

impl ErrorText for RenderingError {
    fn text(&self) -> String {
        match self {
            Self::Running(error) => error.text(),
            Self::NoProject(name) => t!("error.no_project", name = name).to_string(),
        }
    }
}

impl ErrorText for RunningError {
    fn text(&self) -> String {
        match self {
            Self::Trust(error) => return error.text(),
            Self::Copy(error) => return error.text(),
            Self::NotInstalled(program) => t!("error.no_renderer", program = program),
            Self::OtherKind { name, needed, kind } => t!(
                "error.other_kind",
                program = name,
                needed = needed,
                kind = kind
            ),
            Self::TooOld {
                name,
                needed,
                newest,
            } => t!(
                "error.too_old",
                program = name,
                needed = needed,
                newest = newest
            ),
            Self::Folder(reason) => t!("error.not_copied", reason = reason),
            Self::NotRunning => t!("error.not_running"),
            Self::InUse => t!("error.in_use"),
            Self::NotUsable(program, reason) => {
                t!("error.no_browser", program = program, reason = reason)
            }
            Self::Failed(program, reason) => {
                t!("error.failed", program = program, reason = reason)
            }
            Self::TooSlow(program, seconds) => {
                t!("error.no_answer", program = program, seconds = seconds)
            }
            Self::NoFolder(folder) => t!("error.no_folder", folder = folder),
            Self::Cancelled => t!("error.cancelled"),
        }
        .to_string()
    }
}

impl ErrorText for UpdateError {
    fn text(&self) -> String {
        match self {
            Self::ProgramNotFound(program) => t!("error.not_on_this_pc", program = program),
            Self::NotStarted(program, reason) => {
                t!("error.not_started", program = program, reason = reason)
            }
            Self::Failed(program, reason) => {
                t!("error.failed", program = program, reason = reason)
            }
            Self::NoAnswer(program, seconds) => {
                t!("error.no_answer", program = program, seconds = seconds)
            }
            Self::NotUnderstood(reason) => t!("error.release_not_understood", reason = reason),
            Self::WrongFile => t!("error.wrong_download"),
            Self::DoesNotWork(reason) => t!("error.new_version_does_not_work", reason = reason),
            Self::Files(reason) => t!("error.files_not_replaced", reason = reason),
        }
        .to_string()
    }
}

impl ErrorText for WindowError {
    fn text(&self) -> String {
        match self {
            Self::Database(error) => error.text(),
            Self::Lock(reason) => t!("error.window_lock", reason = reason).to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;

    const TEXTS: &str = include_str!("../locales/text.yml");

    #[test]
    fn every_text_in_the_code_is_in_the_text_file_and_the_other_way_round() {
        let mut used = BTreeSet::new();
        read_used_keys(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut used,
        );

        assert_eq!(used, written_keys());
    }

    fn read_used_keys(folder: &Path, used: &mut BTreeSet<String>) {
        // In two parts, so this test doesn't find itself.
        let start = concat!("t", "!(");
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                read_used_keys(&path, used);
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            let keys = source.match_indices(start).filter_map(|(position, _)| {
                // `format!` ends the same way.
                let is_own_word = !source[..position].ends_with(char::is_alphanumeric);
                let rest = source[position + start.len()..].trim_start();
                let key = rest.strip_prefix('"')?.split('"').next()?;
                is_own_word.then(|| key.to_owned())
            });
            used.extend(keys);
        }
    }

    /// Sections start at the margin, keys two spaces in, and languages four.
    fn written_keys() -> BTreeSet<String> {
        let mut section = "";
        let mut keys = BTreeSet::new();
        for line in TEXTS.lines().skip(1) {
            let name = line.trim().trim_end_matches(':');
            match line.len() - line.trim_start().len() {
                0 => section = name,
                2 => _ = keys.insert(format!("{section}.{name}")),
                _ => {}
            }
        }
        keys
    }
}
