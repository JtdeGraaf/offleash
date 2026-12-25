//! The skill for Claude Code that comes with Offleash. The user can have made it their own.

use std::path::Path;
use std::{fs, io};

use include_dir::{Dir, include_dir};

/// As it came with this version.
pub static SKILL: Dir = include_dir!("$CARGO_MANIFEST_DIR/../../skills/offleash-pr");

/// False when the installed one is not from this version, so it stays as it is. Without one, there is nothing to do.
pub fn update_skill(installed: &Path, new: &Path) -> io::Result<bool> {
    if !installed.exists() {
        return Ok(true);
    }
    if !is_from_this_version(installed) {
        return Ok(false);
    }
    for file in fs::read_dir(new)? {
        let file = file?;
        fs::copy(file.path(), installed.join(file.file_name()))?;
    }
    Ok(true)
}

fn is_from_this_version(installed: &Path) -> bool {
    SKILL.files().all(|file| {
        let text = fs::read_to_string(installed.join(file.path()));
        // Git can have changed the ends of the lines.
        text.is_ok_and(|text| {
            file.contents_utf8()
                .is_some_and(|known| known.lines().eq(text.lines()))
        })
    })
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    const FILE: &str = "SKILL.md";

    /// Gives back what is installed after the update.
    fn update(change: impl Fn(String) -> String) -> (bool, String) {
        let (installed, new) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        SKILL.extract(installed.path()).unwrap();
        let file = installed.path().join(FILE);
        fs::write(&file, change(fs::read_to_string(&file).unwrap())).unwrap();
        fs::write(new.path().join(FILE), "new").unwrap();

        let is_done = update_skill(installed.path(), new.path()).unwrap();
        (is_done, fs::read_to_string(&file).unwrap())
    }

    #[test]
    fn a_skill_that_nobody_changed_is_replaced() {
        assert_eq!(update(|text| text), (true, "new".to_owned()));
        let with_windows_lines = update(|text| text.replace('\n', "\r\n"));
        assert_eq!(with_windows_lines, (true, "new".to_owned()));
    }

    #[test]
    fn a_skill_that_the_user_changed_stays() {
        let (is_done, text) = update(|text| text + "My own rule\n");

        assert!(!is_done);
        assert!(text.ends_with("My own rule\n"));
    }

    #[test]
    fn a_skill_that_is_not_there_is_not_made() {
        let folder = TempDir::new().unwrap();
        let missing = folder.path().join("skill");

        assert!(update_skill(&missing, folder.path()).unwrap());
        assert!(!missing.exists());
    }
}
