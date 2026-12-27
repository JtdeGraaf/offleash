//! Keeps what went wrong when Offleash crashes, in a file that stays on this PC. The user decides whether to send it.

use std::backtrace::Backtrace;
use std::fmt::Display;
use std::panic::{set_hook, take_hook};
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use sysinfo::System;

use crate::updates::current_version;

/// The user has not been told about this one.
const NEW: &str = "crash-new.txt";
/// Only the last one is kept.
const TOLD: &str = "crash.txt";

/// From now on, a mistake in this program leaves a file.
pub fn keep_crashes(data_folder: &Path) {
    let file = data_folder.join(NEW);
    let print = take_hook();
    set_hook(Box::new(move |crash| {
        print(crash);
        // There is nobody left to tell when this fails too.
        let _ = fs::write(&file, describe(crash));
    }));
}

/// The same for a window that could not open. Without one, nobody sees why.
pub fn keep_failure(data_folder: &Path, reason: &dyn Display) {
    let _ = fs::write(data_folder.join(NEW), describe(reason));
}

/// Null when there is nothing to tell.
pub fn find_new_crash(data_folder: &Path) -> Option<PathBuf> {
    Some(data_folder.join(NEW)).filter(|file| file.is_file())
}

/// Gives back where the file is from now on.
pub fn mark_crash_as_told(data_folder: &Path) -> io::Result<PathBuf> {
    let told = data_folder.join(TOLD);
    fs::rename(data_folder.join(NEW), &told)?;
    Ok(told)
}

fn describe(crash: &dyn Display) -> String {
    // Only the command, because what follows it is a folder of the user.
    let command = env::args().nth(1).unwrap_or_else(|| "window".to_owned());
    format!(
        "Offleash {} ({command})\n{}\n\n{crash}\n\n{}\n",
        current_version(),
        System::long_os_version().unwrap_or_default(),
        Backtrace::force_capture(),
    )
}
