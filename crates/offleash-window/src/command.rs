//! What the program does when an AI tool or a terminal starts it with a command.

use std::error::Error;
use std::io::{self, Read as _};
use std::path::PathBuf;
use std::{env, fs};

use offleash_core::agent::{HookError, answer_hook};
use offleash_core::comments::{CommentError, CommentStore};
use offleash_core::mcp::{ask_for_window, serve};
use offleash_core::settings::{SettingsFile, find_data_folder};
use offleash_core::window::WindowRequest;

/// Answers a Claude Code hook.
pub fn hook() -> Result<(), Box<dyn Error>> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let folder = find_data_folder()?;
    let settings = SettingsFile::in_folder(&folder).read()?;
    let answer = CommentStore::open(&folder)
        .map_err(|error| HookError::Comments(error.into()))
        .and_then(|mut store| answer_hook(&input, &mut store, settings.longest_hook_text));
    match answer {
        Ok(answer) => print!("{}", answer.unwrap_or_default()),
        // The comments go along the next time.
        Err(HookError::Comments(CommentError::Database(error))) if error.is_busy() => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Offers the MCP tools to the program that started this one.
pub fn mcp() -> Result<(), Box<dyn Error>> {
    serve(find_data_folder()?, start_window)
}

/// Shows a worktree in the open window, or in a new one.
pub fn open(folder: &str, base: Option<&String>) -> Result<(), Box<dyn Error>> {
    let request = WindowRequest {
        // The window can have another current folder.
        worktree: Some(fs::canonicalize(folder)?),
        base: base.cloned(),
        ..Default::default()
    };
    ask_for_window(&find_data_folder()?, &request, start_window)
}

/// Starts this program again, on its own: it must outlive the AI tool, and not hold on to its input and output.
fn start_window() -> io::Result<()> {
    let program: PathBuf = env::current_exe()?;
    open::that_detached(program)
}
