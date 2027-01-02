//! Programs with a window of their own, such as Offleash itself. The user tries them in both versions at once, each in a
//! copy and with a folder of the user that is its own.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{env, fs, io};

use globset::GlobSet;
use sha2::{Digest as _, Sha256};

use crate::comments::Side;
use crate::git::GitError;
use crate::live_programs::{LiveProgram, Start};
pub use crate::platform::CAN_USE_WINDOWS;
use crate::platform::{make_folders_of_user, without_path_mark};
use crate::rendering::live::{
    Copies, KeptCopy, LiveAnswer, LiveFile, Opened, delete_unused_copies, log_in,
};
use crate::rendering::{RenderingError, SCRIPTS};
use crate::running::copies::{Part, find_inside};
use crate::running::programs::find_first;
use crate::running::progress::{Log, Step, Working};
use crate::running::{RunningError, Values, delete_after_stop, fill_in, make_command, run_and_log};
use crate::settings::{DesktopSettings, RenderingSettings, RunSettings, without_data_folder};
use crate::trust::{Trust, find_repository, find_trust, is_at, needs_yes};
use crate::version::{Compared, Version};

const FOLDER: &str = "programs";

/// One that the user can try.
#[derive(Debug, Clone)]
pub struct DesktopProgram {
    /// What its folder is called.
    pub name: String,
    /// From the top of the repository. Empty for the top itself.
    pub folder: String,
    starts_with: Option<PathBuf>,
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
            starts_with: program.starts_with.clone(),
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
                    starts_with: None,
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

/// One version can fail while the other one works. `allowed` is what the user said yes to for this review. `kept` is from
/// the last time this same program was open.
pub fn open_program(
    code: Compared,
    data_folder: &Path,
    program: &DesktopProgram,
    settings: &RenderingSettings,
    allowed: Option<Trust>,
    kept: Option<Copies>,
    working: &Working,
) -> Result<LiveAnswer, RenderingError> {
    let trust = find_trust(code, data_folder)?;
    if needs_yes(trust, allowed) {
        return Ok(LiveAnswer::NeedsTrust(trust));
    }
    let folder = find_inside("", &program.folder)
        .ok_or_else(|| RunningError::NoFolder(program.folder.clone()))?;
    let all_copies = data_folder.join(FOLDER);
    let place = all_copies.join(name_of_copies(code.root, program, trust)?);
    // The work can be that of others since the last time.
    let kept = kept.filter(|kept| kept.are_in(&place));
    let mut copies = match kept {
        Some(kept) => kept,
        None => {
            delete_unused_copies(all_copies, settings.desktop.longest_kept_days);
            Copies::in_kept_folder(place, &program.run.kept_folders)?
        }
    };
    // What the user keeps there is not for the code of somebody else.
    let starts_with = program.starts_with.as_deref();
    let starts_with = starts_with.filter(|_| trust != Trust::WorkOfOthers);
    let start = code.find_before()?;
    let opened = copies.open_both(|side, work, kept| {
        let version = match side {
            Side::Old => start.as_ref()?,
            Side::New => code.version,
        };
        let opening = Opening {
            root: code.root,
            version,
            side,
            program,
            folder: &folder,
            starts_with,
            settings,
            work,
            working,
        };
        let opened = opening.go_through_steps(kept).transpose()?;
        if opened.is_err() {
            working.fail(side);
        }
        Some((log_in(&opening.work), opened))
    });
    working.check()?;
    let desktop = &settings.desktop;
    let (speed, lines) = (desktop.steps_per_second, desktop.shown_log_lines);
    let opened = LiveFile::new(opened, copies, speed, lines);
    Ok(LiveAnswer::Opened(Box::new(opened)))
}

/// All worktrees of a repository share them, so building again goes fast. Not with the work of others, which could leave
/// something behind in what was built.
fn name_of_copies(root: &Path, program: &DesktopProgram, trust: Trust) -> Result<String, GitError> {
    let repository = find_repository(root)?;
    let repository = repository.to_string_lossy();
    let mut place = format!("{}\0{}", without_path_mark(&repository), program.folder);
    if trust == Trust::WorkOfOthers {
        place += &format!("\0{}", root.display());
    }
    let hash = Sha256::digest(place);
    // A build makes long paths of its own, and Windows has a limit for those.
    Ok(hash
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// One version that is on its way.
struct Opening<'a> {
    root: &'a Path,
    version: &'a Version,
    side: Side,
    program: &'a DesktopProgram,
    /// As in the program, and surely inside of the repository.
    folder: &'a Path,
    starts_with: Option<&'a Path>,
    settings: &'a RenderingSettings,
    /// Only for this version, so both can run at the same time.
    work: PathBuf,
    working: &'a Working,
}

impl Opening<'_> {
    /// Null when this version has no such program.
    fn go_through_steps(&self, kept: &mut KeptCopy) -> Result<Option<Opened>, RenderingError> {
        let (run, log) = (&self.program.run, log_in(&self.work));
        let extracted = fs::create_dir_all(&self.work).and_then(|()| SCRIPTS.extract(&self.work));
        extracted.map_err(RunningError::Folder)?;
        // What was said the last time is no longer about this.
        let _ = fs::remove_file(&log);
        self.working.start(self.side, Step::Copying, &log)?;
        let everything = Part {
            folder: "",
            leave_out: &GlobSet::empty(),
            largest: self.settings.largest_copy,
        };
        let updated = kept.copy.update(self.root, self.version, everything);
        // Also when it stopped halfway.
        if !matches!(updated, Ok(false)) {
            kept.built_with = None;
        }
        updated?;
        let folder = kept.copy.folder().join(self.folder);
        if !folder.is_dir() {
            return Ok(None);
        }

        let desktop = &self.settings.desktop;
        if kept.built_with.is_none() && !run.prepare.is_empty() {
            self.working.start(self.side, Step::Building, &log)?;
            let longest = Duration::from_secs(desktop.longest_build_seconds);
            for command in &run.prepare {
                let (name, command) = self.make_command(command, &folder, kept)?;
                run_and_log(name, command, Log(&log), longest, self.working)?;
            }
            kept.built_with = Some(folder.clone());
        }
        self.working.start(self.side, Step::Starting, &log)?;
        let (name, mut command) = self.make_command(&run.start, &folder, kept)?;
        let home = self.make_home().map_err(RunningError::Folder)?;
        // What the user set up goes before.
        for (variable, place) in home {
            if !run.environment.contains_key(&variable) {
                command.env(variable, place);
            }
        }
        let start = Start {
            name: name.to_owned(),
            command,
            opens_window: true,
            uses_windows: true,
            log,
            longest_start: Duration::from_secs(desktop.longest_start_seconds),
            longest_step: Duration::from_secs(desktop.longest_step_seconds),
        };
        Ok(Some(Opened {
            program: LiveProgram::start(start, self.working)?,
            version: None,
        }))
    }

    fn make_command<'a>(
        &self,
        command: &'a [String],
        folder: &Path,
        kept: &KeptCopy,
    ) -> Result<(&'a str, Command), RunningError> {
        let (name, arguments) = command
            .split_first()
            .ok_or_else(|| RunningError::NotInstalled(self.program.name.clone()))?;
        let text = |path: &Path| path.to_string_lossy().replace('\\', "/");
        let values: Values = vec![
            ("{copy}", text(kept.copy.folder())),
            ("{work}", text(&self.work)),
        ];
        let found = find_first(&[fill_in(name, &values)]);
        let found = found.ok_or_else(|| RunningError::NotInstalled(name.clone()))?;
        let environment = &self.program.run.environment;
        let mut command = make_command(&found, arguments, environment, &values);
        without_data_folder(&mut command, environment);
        command.current_dir(folder);
        Ok((name, command))
    }

    /// A folder of the user with nothing from the last time, or both versions would write in the same files, and in those of
    /// the user. Gives the variables that lead to it.
    fn make_home(&self) -> io::Result<Vec<(String, PathBuf)>> {
        let home = self.work.join("home");
        delete_after_stop(|| match fs::remove_dir_all(&home) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            deleted => deleted,
        })?;
        fs::create_dir_all(&home)?;
        if let Some(from) = self.starts_with {
            copy_folder(from, &home)?;
        }
        let mut variables = make_folders_of_user(&home)?;
        let real_home = dirs::home_dir();
        for (variable, usual) in &self.program.run.needed_folders {
            let usual = real_home.as_ref().map(|home| home.join(usual));
            let place = env::var_os(variable).map(PathBuf::from).or(usual);
            variables.extend(place.map(|place| (variable.clone(), place)));
        }
        Ok(variables)
    }
}

/// Links are left out, because they could lead to the real files.
fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (kind, place) = (entry.file_type()?, to.join(entry.file_name()));
        if kind.is_dir() {
            copy_folder(&entry.path(), &place)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), place)?;
        }
    }
    Ok(())
}
