//! Programs with a window of their own, such as Offleash itself. The user tries them in both versions at once, each in a
//! copy and with a folder of the user that is its own.

use std::collections::BTreeSet;
use std::path::Path;

use crate::git::GitError;
pub use crate::platform::CAN_USE_WINDOWS;
use crate::running::progress::Step;
use crate::settings::{DesktopSettings, RunSettings};
use crate::trust::{find_repository, is_at};
use crate::version::Version;

/// One that the user can try.
#[derive(Debug, Clone)]
pub struct DesktopProgram {
    /// What its folder is called.
    pub name: String,
    /// From the top of the repository. Empty for the top itself.
    pub folder: String,
    run: RunSettings,
}

/// What the user set up for this repository, or else what looks like one. Empty on a system where they can't be used yet.
pub fn find_desktop_programs(
    root: &Path,
    version: &Version,
    settings: &DesktopSettings,
) -> Result<Vec<DesktopProgram>, GitError> {
    if !CAN_USE_WINDOWS {
        return Ok(Vec::new());
    }
    let repository = find_repository(root)?;
    let name_of = |folder: &str| {
        let folder = if folder.is_empty() {
            &repository
        } else {
            Path::new(folder)
        };
        folder
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let own = settings.programs.iter();
    let own = own.filter(|program| is_at(&program.repository, &repository));
    let own: Vec<_> = own
        .map(|program| DesktopProgram {
            name: name_of(&program.folder),
            folder: program.folder.clone(),
            run: program.run.clone(),
        })
        .collect();
    if !own.is_empty() {
        return Ok(own);
    }

    let files: BTreeSet<String> = version.list_files(root)?.into_iter().collect();
    let mut found = Vec::new();
    for kind in settings.kinds.values() {
        let folder_of = |file: &str| {
            file.rsplit_once('/')
                .map_or("", |(folder, _)| folder)
                .to_owned()
        };
        let is_complete = |file: &&String| {
            let folder = Path::new(file).parent().unwrap_or(Path::new(""));
            let beside = folder
                .join(&kind.beside)
                .to_string_lossy()
                .replace('\\', "/");
            kind.project.is_match(file) && (kind.beside.is_empty() || files.contains(&beside))
        };
        let projects = files.iter().filter(is_complete).cloned().collect();
        for (file, content) in version.read_files(root, projects)? {
            let content = String::from_utf8_lossy(&content);
            if kind.has.iter().all(|pattern| pattern.is_match(&content)) {
                let folder = folder_of(&file);
                found.push(DesktopProgram {
                    name: name_of(&folder),
                    folder,
                    run: kind.run.clone(),
                });
            }
        }
    }
    found.sort_by(|one, other| one.folder.cmp(&other.folder));
    Ok(found)
}

/// What has to be done before both versions are open.
pub fn steps_to_open(program: &DesktopProgram) -> Vec<Step> {
    let builds = !program.run.prepare.is_empty();
    let steps = [
        Some(Step::Copying),
        builds.then_some(Step::Building),
        Some(Step::Starting),
    ];
    steps.into_iter().flatten().collect()
}
