//! Opens a line of code in the user's own editor.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, io};

use thiserror::Error;

use crate::settings::EditorSettings;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Error)]
pub enum EditorError {
    #[error("{0} is not on this PC")]
    ProgramNotFound(String),
    #[error("{0} does not exist")]
    NoFile(PathBuf),
    #[error("the editor could not be started: {0}")]
    NotStarted(#[source] io::Error),
}

pub fn open_in_editor(
    editor: &EditorSettings,
    file: &Path,
    line: usize,
) -> Result<(), EditorError> {
    // An editor would make an empty one.
    if !file.is_file() {
        return Err(EditorError::NoFile(file.to_owned()));
    }
    let program = find_program(&editor.program)
        .ok_or_else(|| EditorError::ProgramNotFound(editor.program.clone()))?;
    let mut command = Command::new(program);
    command.args(arguments_for(editor, file, line));
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    command.spawn().map_err(EditorError::NotStarted)?;
    Ok(())
}

/// In the folders of `PATH`, never in the folder Offleash was started in. A full path is used as it is.
fn find_program(name: &str) -> Option<PathBuf> {
    if Path::new(name).is_absolute() {
        return Some(PathBuf::from(name)).filter(|program| program.is_file());
    }
    let folders = env::var_os("PATH")?;
    env::split_paths(&folders)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(name))
        .find(|program| program.is_file())
}

fn arguments_for(editor: &EditorSettings, file: &Path, line: usize) -> Vec<String> {
    let (path, line) = (file.to_string_lossy(), line.to_string());
    let arguments = editor.arguments.iter();
    arguments
        // The path comes last, because its own name could have {line} in it.
        .map(|argument| argument.replace("{line}", &line).replace("{path}", &path))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(program: &str) -> EditorSettings {
        EditorSettings {
            program: program.to_owned(),
            arguments: vec!["--goto".to_owned(), "{path}:{line}".to_owned()],
        }
    }

    #[test]
    fn fills_in_the_file_and_the_line() {
        let arguments = arguments_for(&editor("code.cmd"), Path::new("C:/a {line}/b.cs"), 12);

        assert_eq!(arguments, ["--goto", "C:/a {line}/b.cs:12"]);
    }

    #[test]
    fn says_when_the_file_or_the_editor_is_missing() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let open = |program: &str, file: &Path| open_in_editor(&editor(program), file, 1);

        assert!(matches!(
            open("no-such-editor.exe", &here),
            Err(EditorError::ProgramNotFound(_))
        ));
        assert!(matches!(
            open("no-such-editor.exe", Path::new("C:/no/such/file")),
            Err(EditorError::NoFile(_))
        ));
    }
}
