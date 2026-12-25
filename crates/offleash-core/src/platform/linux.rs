use std::io::{self, ErrorKind, Stdout};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

use rustix::event::{PollFd, PollFlags, Timespec, poll};

const MAY_RUN: u32 = 0o111;

/// Linux opens no console.
pub(crate) fn hide_console(_: &mut Command) {}

/// How the file of a program can be called.
pub(crate) fn file_names(program: &str) -> Vec<String> {
    vec![program.to_owned()]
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

#[cfg(test)]
mod tests {
    use std::fs;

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
    fn a_backslash_stays_part_of_the_name() {
        assert_eq!(with_slashes(r"back\slash.txt"), r"back\slash.txt");
    }
}
