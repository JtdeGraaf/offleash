//! What a program is asked for one picture.

use std::path::{Path, PathBuf};

use crate::running::Values;
use crate::settings::RenderingSettings;

/// What is filled in for a program.
pub struct Job {
    pub program: PathBuf,
    pub project: PathBuf,
    pub picture: PathBuf,
    /// Made empty each time a program starts.
    pub empty_folder: PathBuf,
    pub values: Values,
}

impl Job {
    pub fn new(
        program: PathBuf,
        work: &Path,
        project: &Path,
        file: &Path,
        settings: &RenderingSettings,
    ) -> Self {
        let picture = work.join("picture.png");
        let empty_folder = work.join("empty");
        let text = |path: &Path| path.to_string_lossy().replace('\\', "/");
        let in_project = file.strip_prefix(project).unwrap_or(file);
        let values = vec![
            ("{file}", text(file)),
            ("{fileInProject}", text(in_project)),
            ("{address}", as_address(&text(file))),
            ("{picture}", text(&picture)),
            ("{work}", text(work)),
            ("{emptyFolder}", text(&empty_folder)),
            ("{width}", settings.width.to_string()),
            ("{height}", settings.height.to_string()),
        ];
        Self {
            program,
            project: project.to_owned(),
            picture,
            empty_folder,
            values,
        }
    }
}

/// Of a file, for a browser.
fn as_address(path: &str) -> String {
    let mut address = String::from(if path.starts_with('/') {
        "file://"
    } else {
        "file:///"
    });
    for byte in path.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b':' | b'.' | b'-' | b'_' | b'~' => {
                address.push(byte.into());
            }
            _ => address.push_str(&format!("%{byte:02X}")),
        }
    }
    address
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_has_no_letters_with_another_meaning() {
        assert_eq!(
            as_address("C:/my shop/#1/é.html"),
            "file:///C:/my%20shop/%231/%C3%A9.html"
        );
        assert_eq!(as_address("/shop/a.html"), "file:///shop/a.html");
    }
}
