use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, ErrorKind, PipeReader, PipeWriter, Stdout, pipe};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::{env, thread};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, Signal, kill_process_group};

use crate::platform::Look;
use crate::user_input::Input;

const MAY_RUN: u32 = 0o111;
/// Each of them names a screen.
const SCREEN_VARIABLES: [&str; 3] = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"];
/// In the folder for app data.
pub(crate) const START_MENU_FOLDER: &str = "applications";
pub(crate) const START_MENU_ENTRY: &str = "offleash.desktop";
const ENTRY_TEXT: &str = include_str!("../../assets/offleash.desktop");
const ICON: &str = include_str!("../../../offleash-window/assets/icon/offleash.svg");

/// A browser expects its pipes at 3 and 4.
const MOVE_PIPES: &str = r#"exec 3<&0 4>&1 </dev/null >/dev/null; exec "$0" "$@""#;

/// Linux opens no console.
pub(crate) fn hide_console(_: &mut Command) {}

/// A program with everything it starts. All of it stops when this is gone.
pub(crate) struct Family(Pid);

impl Family {
    pub(crate) fn start(command: &mut Command) -> io::Result<(Child, Self)> {
        let first = command.process_group(0).spawn()?;
        let family = Self(Pid::from_child(&first));
        Ok((first, family))
    }
}

impl Drop for Family {
    fn drop(&mut self) {
        // This fails when all of it has stopped already.
        let _ = kill_process_group(self.0, Signal::KILL);
    }
}

/// To write after what is there. It makes the file when needed.
pub(crate) fn open_at_end(path: &Path) -> io::Result<File> {
    File::options().create(true).append(true).open(path)
}

/// Starts a browser that listens to a pipe, and answers in another one. No other program can get to them. `log` gets what
/// it says.
pub(crate) fn start_with_pipes(
    command: Command,
    log: File,
) -> io::Result<(Child, Family, PipeReader, PipeWriter)> {
    let (questions, writer) = pipe()?;
    let (reader, answers) = pipe()?;
    let mut shell = Command::new("sh");
    shell
        .args(["-c", MOVE_PIPES])
        .arg(command.get_program())
        .args(command.get_args())
        .arg("--remote-debugging-pipe")
        .stdin(questions)
        .stdout(answers)
        .stderr(log);
    if let Some(folder) = command.get_current_dir() {
        shell.current_dir(folder);
    }
    // The shell becomes the browser.
    let (first, family) = Family::start(&mut shell)?;
    Ok((first, family, reader, writer))
}

pub(crate) fn add_arguments(command: &mut Command, arguments: impl Iterator<Item = String>) {
    command.args(arguments);
}

/// How the file of a program can be called.
pub(crate) fn file_names(program: &str) -> Vec<String> {
    vec![program.to_owned()]
}

/// What `scripts/package.sh` calls the release for this system.
pub(crate) fn release_file(version: &str) -> String {
    format!("offleash-{version}-linux-x64.tar.gz")
}

/// Null, because the programs of the system are on `PATH`.
pub(crate) fn system_folder() -> Option<PathBuf> {
    None
}

pub(crate) fn is_program(file: &Path) -> bool {
    file.metadata()
        .is_ok_and(|file| file.is_file() && file.permissions().mode() & MAY_RUN != 0)
}

/// The path as git writes it. A `\` can be part of a name here.
pub(crate) fn with_slashes(path: &str) -> String {
    path.to_owned()
}

/// The path as the user knows it.
pub(crate) fn without_path_mark(path: &str) -> &str {
    path
}

/// Fails when nobody reads the output any more.
pub fn check_reader(output: &Stdout) -> io::Result<()> {
    let mut asked = [PollFd::new(output, PollFlags::empty())];
    poll(&mut asked, Some(&Timespec::default()))?;
    if asked[0]
        .revents()
        .intersects(PollFlags::ERR | PollFlags::HUP)
    {
        return Err(ErrorKind::BrokenPipe.into());
    }
    Ok(())
}

/// Fails when a window has nowhere to go, such as when an AI tool passes on only a few variables.
pub fn check_screen() -> io::Result<()> {
    check_screen_in(|name| env::var_os(name))
}

fn check_screen_in(read: impl Fn(&str) -> Option<OsString>) -> io::Result<()> {
    let has_value = |name: &str| read(name).is_some_and(|value| !value.is_empty());
    if SCREEN_VARIABLES.into_iter().any(has_value) {
        return Ok(());
    }
    Err(io::Error::other(
        "Offleash is closed, and this program can't open its window: DISPLAY and WAYLAND_DISPLAY are not set. \
         Start Offleash from the start menu, and what was asked for opens there",
    ))
}

/// Linux finds the icon with it, in `offleash.desktop`.
pub fn app_id(_: &Path) -> String {
    "offleash".to_owned()
}

/// Linux has no place for a window that is never on screen, so it opens as always.
pub(crate) fn out_of_sight(command: Command) -> io::Result<Command> {
    Ok(command)
}

/// Whether a program without a script can be used in Offleash.
pub const CAN_USE_WINDOWS: bool = false;

/// Gives the variables that make this the folder of the user for a program.
pub(crate) fn make_folders_of_user(home: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let variables = [
        ("HOME", ""),
        ("XDG_CONFIG_HOME", ".config"),
        ("XDG_DATA_HOME", ".local/share"),
        ("XDG_STATE_HOME", ".local/state"),
        ("XDG_CACHE_HOME", ".cache"),
    ];
    let variables = variables.into_iter().map(|(variable, folder)| {
        let folder = home.join(folder);
        fs::create_dir_all(&folder)?;
        Ok((variable.to_owned(), folder))
    });
    variables.collect()
}

/// Linux can't do that yet.
pub(crate) fn through_itself(_: &str, _: &Command) -> io::Result<Command> {
    Err(ErrorKind::Unsupported.into())
}

pub(crate) fn command_after(_: &str) -> io::Result<Command> {
    Err(ErrorKind::Unsupported.into())
}

/// There is never one, because Linux has no way yet to use the windows of another program.
#[derive(Default)]
pub(crate) struct ProgramWindows;

impl ProgramWindows {
    pub(crate) fn new() -> Self {
        Self
    }

    pub(crate) fn look(&mut self) -> Option<Look> {
        None
    }

    pub(crate) fn act(&mut self, _: &Input) {}
}

/// None is needed here.
pub fn run_own_command(_: &str) -> Option<io::Result<u32>> {
    None
}

/// Starts a program that outlives this one, and doesn't hold on to its input and output.
pub fn start_alone(program: &Path) -> io::Result<()> {
    let mut started = Command::new(program)
        // Closing the terminal ends every program in its group.
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Linux keeps a program that ended in its list until somebody waited for it.
    thread::spawn(move || started.wait());
    Ok(())
}

/// The icon goes beside it, because Linux can't read it from the program.
pub(crate) fn write_start_menu_entry(program: &Path, entry: &Path) -> io::Result<()> {
    let icon = entry.with_extension("svg");
    fs::write(&icon, ICON)?;
    let text = ENTRY_TEXT
        .replace("{program}", &in_quotes(&program.to_string_lossy()))
        .replace("{icon}", &icon.to_string_lossy());
    fs::write(entry, text)
}

/// These mean something else in the command of a start menu entry.
fn in_quotes(program: &str) -> String {
    let mut quoted = String::new();
    for letter in program.chars() {
        match letter {
            '%' => quoted.push('%'),
            // Once for the command, and once for the file it is in.
            '\\' => quoted.push_str(r"\\\"),
            '"' | '`' | '$' => quoted.push_str(r"\\"),
            _ => {}
        }
        quoted.push(letter);
    }
    quoted
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn only_a_file_that_may_run_is_a_program() {
        let folder = TempDir::new().unwrap();
        let file = folder.path().join("code");
        fs::write(&file, "").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!is_program(&file));

        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_program(&file));
        assert!(!is_program(folder.path()));
    }

    #[test]
    fn a_window_needs_a_screen() {
        let with = |known: &'static str, value: &'static str| {
            check_screen_in(move |name| (name == known).then(|| value.into())).is_ok()
        };

        assert!(with("DISPLAY", ":0"));
        assert!(with("WAYLAND_DISPLAY", "wayland-0"));
        assert!(!with("DISPLAY", ""));
        assert!(!with("HOME", "/home/jan"));
    }

    #[test]
    fn a_folder_name_with_odd_letters_stays_one_program() {
        assert_eq!(in_quotes("/home/jan/my apps"), "/home/jan/my apps");
        assert_eq!(in_quotes("50% $x"), r"50%% \\$x");
        assert_eq!(in_quotes(r"a\b"), r"a\\\\b");
    }

    #[test]
    fn a_backslash_stays_part_of_the_name() {
        assert_eq!(with_slashes(r"back\slash.txt"), r"back\slash.txt");
    }
}
