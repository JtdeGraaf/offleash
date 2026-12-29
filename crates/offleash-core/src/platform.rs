//! Everything that is different on Windows and Linux. The rest of the code never asks which one it runs on.

#[cfg(windows)]
#[path = "platform/windows.rs"]
mod system;

#[cfg(not(windows))]
#[path = "platform/linux.rs"]
mod system;

pub(crate) use system::{
    Family, START_MENU_ENTRY, START_MENU_FOLDER, add_arguments, file_names, hide_console,
    is_program, open_at_end, out_of_sight, release_file, start_with_pipes, system_folder,
    with_slashes, without_path_mark, write_start_menu_entry,
};
pub use system::{app_id, check_reader, check_screen, run_own_command, start_alone};
