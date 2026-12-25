//! Everything that is different on Windows and Linux. The rest of the code never asks which one it runs on.

#[cfg(windows)]
#[path = "platform/windows.rs"]
mod system;

#[cfg(not(windows))]
#[path = "platform/linux.rs"]
mod system;

pub use system::{check_reader, start_alone};
pub(crate) use system::{file_names, hide_console, is_program, with_slashes, without_path_mark};
