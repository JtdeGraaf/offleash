//! What the program does when an AI tool or a terminal starts it with a command.

use std::error::Error;
use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::process::exit;
use std::sync::Arc;
use std::time::Duration;
use std::{env, fs, thread};

use offleash_core::agent::{HookError, Waited, answer_hook, wait_for_comments};
use offleash_core::comments::{CommentError, WorktreeKey};
use offleash_core::mcp::{StartWindow, ask_for_window, serve};
use offleash_core::platform::{check_reader, check_screen, start_alone};
use offleash_core::sessions::{Sessions, current_session, session_process};
use offleash_core::settings::{SettingsFile, find_data_folder};
use offleash_core::updates::current_version;
use offleash_core::window::WindowRequest;

/// How a hook in the background tells Claude Code to go on.
const WAKE: i32 = 2;

/// Answers a Claude Code hook.
pub fn hook() -> Result<(), Box<dyn Error>> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let folder = find_data_folder()?;
    let settings = SettingsFile::in_folder(&folder).read_or_defaults();
    match answer_hook(
        &input,
        &folder,
        settings.longest_hook_text,
        session_process(),
        print_now,
    ) {
        Ok(()) => {}
        // The comments go along the next time.
        Err(HookError::Comments(CommentError::Database(error))) if error.is_busy() => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Waits after Claude Code stopped, and wakes it when the user comments on a review that it opened.
pub fn wait() -> Result<(), Box<dyn Error>> {
    let input = io::read_to_string(io::stdin())?;
    let folder = find_data_folder()?;
    let settings = SettingsFile::in_folder(&folder).read_or_defaults();
    let pause = || {
        thread::sleep(Duration::from_millis(settings.refresh_milliseconds));
        check_reader(&io::stdout())
    };
    let waited = wait_for_comments(
        &input,
        &folder,
        settings.longest_hook_text,
        pause,
        print_now,
    )?;
    if waited == Waited::HandedOver {
        exit(WAKE);
    }
    Ok(())
}

/// Fails when nobody reads it any more.
fn print_now(text: &str) -> io::Result<()> {
    let mut output = io::stdout();
    output.write_all(text.as_bytes())?;
    output.flush()
}

/// Offers the MCP tools to the program that started this one.
pub fn mcp() -> Result<(), Box<dyn Error>> {
    serve(find_data_folder()?, start_window()?)
}

/// Shows a worktree in the open window, or in a new one.
pub fn open(folder: &str, base: Option<&String>) -> Result<(), Box<dyn Error>> {
    let data_folder = find_data_folder()?;
    if let (Some(session), Some(worktree)) =
        (current_session(), WorktreeKey::find(Path::new(folder)))
    {
        Sessions::open(&data_folder)?.link(&session, None, &worktree)?;
    }
    let request = WindowRequest {
        // The window can have another current folder.
        worktree: Some(fs::canonicalize(folder)?),
        base: base.cloned(),
        ..Default::default()
    };
    ask_for_window(&data_folder, &request, &start_window()?)
}

/// Starts this program again. It must outlive the AI tool.
fn start_window() -> io::Result<StartWindow> {
    // Looked up now, because an update gives this program another name.
    let program = env::current_exe()?;
    Ok(Arc::new(move || {
        check_screen()?;
        start_alone(&program)
    }))
}

/// An update asks a new version for it, to see that it works.
pub fn version() {
    println!("{}", current_version());
}
