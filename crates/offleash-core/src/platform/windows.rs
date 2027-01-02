mod program_windows;

use std::fs::File;
use std::io::{
    self, ErrorKind, PipeReader, PipeWriter, Seek as _, SeekFrom, Stdout, Write as _, pipe,
};
use std::os::windows::io::{AsHandle as _, AsRawHandle};
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::{env, fs, thread};

use win32job::{ExtendedLimitInfo, Job};
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
use winsafe::co::{CLSCTX, CLSID, COINIT, CREATE, DESKTOP_RIGHTS, HRESULT, STARTF};
use winsafe::prelude::*;
use winsafe::{
    CoCreateInstance, CoInitializeEx, CreateProcess, GetCommandLine, HDESK, HPIPE, IPersistFile,
    IShellLink, IUnknown, STARTUPINFO, WString,
};

pub(crate) use program_windows::ProgramWindows;

const OUT_OF_SIGHT: &str = "out-of-sight";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// In the folder for app data.
pub(crate) const START_MENU_FOLDER: &str = "Microsoft/Windows/Start Menu/Programs";
pub(crate) const START_MENU_ENTRY: &str = "Offleash.lnk";
const PROGRAM_ENDINGS: [&str; 3] = [".exe", ".cmd", ".bat"];
/// Two browsers that start at the same moment would get each other's pipes, and then nobody hears that one stopped.
static ONE_START: Mutex<()> = Mutex::new(());
/// Windows puts it in front of a full path.
const PATH_MARK: &str = r"\\?\";

/// Without this Windows opens a console for every command, because the app has none itself.
pub(crate) fn hide_console(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
}

/// A program with everything it starts. All of it stops when this is gone, also when Offleash was stopped by force.
pub(crate) struct Family {
    _job: Job,
}

impl Family {
    pub(crate) fn start(command: &mut Command) -> io::Result<(Child, Self)> {
        let job = Job::create_with_limit_info(ExtendedLimitInfo::new().limit_kill_on_job_close());
        let job = job.map_err(io::Error::other)?;
        let mut first = command.spawn()?;
        if let Err(error) = job.assign_process(first.as_raw_handle() as isize) {
            // It can have stopped already, and then there is nothing to stop.
            if first.try_wait()?.is_none() {
                first.kill()?;
                return Err(io::Error::other(error));
            }
        }
        Ok((first, Self { _job: job }))
    }
}

/// To write after what is there. It makes the file when needed. Not with `append`, because Git Bash and other shells from
/// Linux write nothing in a file that was opened like that.
pub(crate) fn open_at_end(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    let mut file = options
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    file.seek(SeekFrom::End(0))?;
    Ok(file)
}

/// Starts a browser that listens to a pipe, and answers in another one. No other program can get to them. `log` gets what
/// it says.
pub(crate) fn start_with_pipes(
    mut command: Command,
    log: File,
) -> io::Result<(Child, Family, PipeReader, PipeWriter)> {
    let (questions, writer) = pipe()?;
    let (reader, answers) = pipe()?;
    let number = |pipe: &dyn AsRawHandle| pipe.as_raw_handle() as usize;
    let pipes = format!(
        "--remote-debugging-io-pipes={},{}",
        number(&questions),
        number(&answers)
    );
    command
        .args(["--remote-debugging-pipe", &pipes])
        .stdout(Stdio::null())
        .stderr(log);
    let _turn = ONE_START.lock().unwrap_or_else(PoisonError::into_inner);
    // Only while it starts. Any program that starts at the same moment would get them too.
    pass_on(&questions, true)?;
    pass_on(&answers, true)?;
    let started = Family::start(&mut command);
    pass_on(&questions, false)?;
    pass_on(&answers, false)?;
    let (first, family) = started?;
    Ok((first, family, reader, writer))
}

/// Whether a program that is started gets this pipe too.
#[expect(unsafe_code, reason = "no library offers this")]
fn pass_on(pipe: &impl AsRawHandle, is_passed_on: bool) -> io::Result<()> {
    let flags = if is_passed_on { HANDLE_FLAG_INHERIT } else { 0 };
    // Safe, because the pipe is open for as long as it is borrowed.
    let is_set = unsafe { SetHandleInformation(pipe.as_raw_handle(), HANDLE_FLAG_INHERIT, flags) };
    if is_set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// How the file of a program can be called. `code` is `code.cmd`.
pub(crate) fn file_names(program: &str) -> Vec<String> {
    if Path::new(program).extension().is_some() {
        return vec![program.to_owned()];
    }
    PROGRAM_ENDINGS
        .map(|ending| format!("{program}{ending}"))
        .into()
}

/// What `scripts/package.sh` calls the release for this system.
pub(crate) fn release_file(version: &str) -> String {
    format!("offleash-{version}-windows-x64.zip")
}

/// Where the programs of Windows itself are. Git can put others with the same name before them on `PATH`.
pub(crate) fn system_folder() -> Option<PathBuf> {
    env::var_os("SystemRoot").map(|folder| Path::new(&folder).join("System32"))
}

/// The console has its own idea of quotes, so what it has to do is given to it as it is.
pub(crate) fn add_arguments(command: &mut Command, arguments: impl Iterator<Item = String>) {
    let program = Path::new(command.get_program()).file_stem();
    let is_console = program.is_some_and(|name| name.eq_ignore_ascii_case("cmd"));
    let arguments: Vec<String> = arguments.collect();
    match arguments.as_slice() {
        [before @ .., does, text] if is_console && does.eq_ignore_ascii_case("/c") => {
            command
                .args(before)
                .arg(does)
                .raw_arg(format!("\"{text}\""));
        }
        _ => {
            command.args(arguments);
        }
    }
}

pub(crate) fn is_program(file: &Path) -> bool {
    let name = file.to_string_lossy().to_lowercase();
    let ending = PROGRAM_ENDINGS
        .iter()
        .find(|ending| name.ends_with(*ending));
    ending.is_some() && file.is_file()
}

/// The path as git writes it.
pub(crate) fn with_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

/// The path as the user knows it.
pub(crate) fn without_path_mark(path: &str) -> &str {
    let is_drive = |path: &&str| path.as_bytes().get(1) == Some(&b':');
    path.strip_prefix(PATH_MARK)
        .filter(is_drive)
        .unwrap_or(path)
}

/// Fails when nobody reads the output any more.
pub fn check_reader(output: &Stdout) -> io::Result<()> {
    // Writing nothing still fails then.
    let mut output = File::from(output.as_handle().try_clone_to_owned()?);
    output.write(&[]).map(|_| ())
}

/// Windows always has a place for a window.
pub fn check_screen() -> io::Result<()> {
    Ok(())
}

/// What Windows calls a program that has no name for itself. With another one, a pinned Offleash would get a second
/// place in the taskbar.
pub fn app_id(program: &Path) -> String {
    program.to_string_lossy().into_owned()
}

/// The same command, for a program that opens a window. That window is never on screen, and never takes the keyboard from
/// the user. Only who starts a program can put it on another desktop, and Rust can't, so this program does it in between.
pub(crate) fn out_of_sight(command: Command) -> io::Result<Command> {
    through_itself(OUT_OF_SIGHT, &command)
}

/// Starts this program once more with a command of its own, which starts the other one.
pub(crate) fn through_itself(own_command: &str, command: &Command) -> io::Result<Command> {
    let mut between = Command::new(env::current_exe()?);
    hide_console(&mut between);
    between.arg(own_command).arg(command.get_program());
    let arguments: Vec<_> = command.get_args().collect();
    match arguments.as_slice() {
        // `add_arguments` gave this one its quotes already.
        [before @ .., does, text] if does.eq_ignore_ascii_case("/c") => {
            between.args(before).arg(does).raw_arg(text);
        }
        _ => {
            between.args(arguments);
        }
    }
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => between.env(name, value),
            None => between.env_remove(name),
        };
    }
    if let Some(folder) = command.get_current_dir() {
        between.current_dir(folder);
    }
    Ok(between)
}

/// The command that comes after one of its own, as it was written, so nothing in it gets other quotes.
pub(crate) fn command_after(own_command: &str) -> io::Result<Command> {
    let asked = text_after(own_command)?;
    let (program, arguments) = match asked.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').ok_or(ErrorKind::InvalidInput)?,
        None => asked.split_once(' ').unwrap_or((&asked, "")),
    };
    let mut command = Command::new(program);
    hide_console(&mut command);
    command.raw_arg(arguments.trim_start());
    Ok(command)
}

fn text_after(own_command: &str) -> io::Result<String> {
    let own = GetCommandLine();
    let asked = own.split_once(&format!(" {own_command} "));
    Ok(asked.ok_or(ErrorKind::InvalidInput)?.1.to_owned())
}

/// Whether a program without a script can be used in Offleash.
pub const CAN_USE_WINDOWS: bool = true;

/// Gives the variables that make this the folder of the user for a program. Windows itself looks at the first one, when a
/// program asks where to keep its data. It tells nothing about a folder that is not there.
pub(crate) fn make_folders_of_user(home: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    for folder in ["Desktop", "Documents", "Downloads"] {
        fs::create_dir_all(home.join(folder))?;
    }
    let variables = [
        ("USERPROFILE", ""),
        ("APPDATA", r"AppData\Roaming"),
        ("LOCALAPPDATA", r"AppData\Local"),
        ("TEMP", r"AppData\Local\Temp"),
        ("TMP", r"AppData\Local\Temp"),
        // Programs from other systems look at this one.
        ("HOME", ""),
    ];
    let variables = variables.into_iter().map(|(variable, folder)| {
        let folder = home.join(folder);
        fs::create_dir_all(&folder)?;
        Ok((variable.to_owned(), folder))
    });
    let mut variables = variables.collect::<io::Result<Vec<_>>>()?;
    // Old programs put these two behind each other.
    let whole = home.to_string_lossy();
    if let Some((drive, path)) = whole
        .split_at_checked(2)
        .filter(|(drive, _)| drive.ends_with(':'))
    {
        variables.push(("HOMEDRIVE".to_owned(), drive.into()));
        variables.push(("HOMEPATH".to_owned(), path.into()));
    }
    Ok(variables)
}

/// A command that Offleash only gives to itself, and how it ended. Null when it is not one.
pub fn run_own_command(name: &str) -> Option<io::Result<u32>> {
    (name == OUT_OF_SIGHT).then(run_out_of_sight)
}

/// Runs the program after the command on a desktop that is never on screen. That is gone when nothing on it runs any more.
fn run_out_of_sight() -> io::Result<u32> {
    let asked = text_after(OUT_OF_SIGHT)?;
    let name = format!("offleash-{}", process::id());
    let _desktop = HDESK::CreateDesktop(&name, None, DESKTOP_RIGHTS::GENERIC_ALL, None)
        .map_err(io::Error::other)?;

    let mut name = WString::from_str(&name);
    let mut start = STARTUPINFO::default();
    start.set_lpDesktop(Some(&mut name));
    start.dwFlags = STARTF::USESTDHANDLES;
    start.hStdInput = as_pipe(&io::stdin());
    start.hStdOutput = as_pipe(&io::stdout());
    start.hStdError = as_pipe(&io::stderr());
    let started = CreateProcess(
        None,
        Some(&asked),
        None,
        None,
        true,
        CREATE::NO_WINDOW,
        &[],
        None,
        &mut start,
    );
    let started = started.map_err(io::Error::other)?;
    let process = &started.hProcess;
    process
        .WaitForSingleObject(None)
        .map_err(io::Error::other)?;
    process.GetExitCodeProcess().map_err(io::Error::other)
}

#[expect(unsafe_code, reason = "both libraries have a type of their own for it")]
fn as_pipe(own: &impl AsRawHandle) -> HPIPE {
    // Safe, because this only copies the number, and what the program got at its start stays open until it ends.
    unsafe { HPIPE::from_ptr(own.as_raw_handle()) }
}

/// Starts a program that outlives this one, and doesn't hold on to its input and output.
pub fn start_alone(program: &Path) -> io::Result<()> {
    open::that_detached(program)
}

pub(crate) fn write_start_menu_entry(program: &Path, entry: &Path) -> io::Result<()> {
    let program = program.to_string_lossy();
    let entry = entry.to_string_lossy();
    // Windows prepares a thread for shortcuts in one of two ways, and another one may need the other way.
    thread::scope(|scope| {
        let writing = scope.spawn(|| write_shortcut(&program, &entry));
        writing.join().expect("writing a shortcut never panics")
    })
    .map_err(|error| io::Error::other(error.to_string()))
}

fn write_shortcut(program: &str, entry: &str) -> Result<(), HRESULT> {
    let _prepared = CoInitializeEx(COINIT::APARTMENTTHREADED)?;
    let shortcut: IShellLink =
        CoCreateInstance(&CLSID::ShellLink, None::<&IUnknown>, CLSCTX::INPROC_SERVER)?;
    shortcut.SetPath(program)?;
    let file: IPersistFile = shortcut.QueryInterface()?;
    file.Save(Some(entry), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_can_be_named_without_its_ending() {
        assert_eq!(file_names("code"), ["code.exe", "code.cmd", "code.bat"]);
        assert_eq!(file_names("rider64.exe"), ["rider64.exe"]);
    }

    #[test]
    fn paths_are_shown_as_the_user_knows_them() {
        assert_eq!(without_path_mark(r"\\?\C:\code\shop"), r"C:\code\shop");
        assert_eq!(
            without_path_mark(r"\\?\UNC\server\shop"),
            r"\\?\UNC\server\shop"
        );
        assert_eq!(with_slashes(r"src\Page.java"), "src/Page.java");
    }
}
