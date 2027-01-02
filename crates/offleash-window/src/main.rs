// Release builds open without a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod background;
mod branch_name;
mod browser_choice;
mod command;
mod comments;
mod desktop_programs;
mod error_text;
mod following;
mod grid;
mod history;
mod icons;
mod inbox;
mod jump;
mod live_file;
mod menus;
mod notes;
mod notice;
mod notifying;
mod other_programs;
mod peek;
mod pull_requests;
mod rendering;
mod review;
mod reviewed_mark;
mod sections;
mod session;
mod settings_page;
mod setup;
mod shell;
mod side_by_side;
mod side_panel;
mod theme;
mod time;
mod used_versions;
mod web_pages;

use std::env;
use std::error::Error;
use std::process::exit;
use std::time::Duration;

use gpui_kit::{AppContext as _, TitlebarOptions, WindowOptions, application, init, open_window};
use offleash_core::crashes::{keep_crashes, keep_failure};
use offleash_core::installation::Installation;
use offleash_core::live_programs::in_between::run_in_between;
use offleash_core::platform::{app_id, check_screen, run_own_command};
use offleash_core::screen_thread::ScreenThread;
use offleash_core::settings::find_data_folder;
use offleash_core::window::{WindowRequest, WindowRequests, claim_window};
use rust_i18n::t;

use crate::background::finish_last_work;
use crate::icons::Icons;
use crate::shell::Shell;

rust_i18n::i18n!("locales", fallback = "en");

const LONGEST_LAST_WORK: Duration = Duration::from_secs(5);

const USAGE: &str = "usage: offleash [open <worktree folder> [<base branch or commit>] | mcp | hook | wait | version]";

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    // Without a data folder, the command itself tells about it.
    if let Ok(folder) = find_data_folder() {
        keep_crashes(&folder);
    }
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let run_own = |first: &&str| run_own_command(first).or_else(|| run_in_between(first));
    if let Some(ended) = words.first().and_then(run_own) {
        match ended {
            Ok(status) => exit(status as i32),
            Err(error) => fail(&error),
        }
    }
    let result = match words.as_slice() {
        [] => show_window(),
        ["open", folder] => command::open(folder, None),
        ["open", folder, _] => command::open(folder, arguments.last()),
        ["version"] => {
            command::version();
            Ok(())
        }
        ["mcp"] => command::mcp(),
        ["hook"] => command::hook(),
        ["wait"] => command::wait(),
        _ => Err(USAGE.into()),
    };
    if let Err(error) = result {
        fail(&*error);
    }
}

fn fail(error: &dyn Error) -> ! {
    eprintln!("offleash: {error}");
    exit(1)
}

fn show_window() -> Result<(), Box<dyn Error>> {
    let data_folder = find_data_folder()?;
    let Some(lock) = claim_window(&data_folder)? else {
        // It is open already, so that one comes to the front.
        WindowRequests::open(&data_folder)?.ask(&WindowRequest::default())?;
        return Ok(());
    };

    // Without one the window library starts all the same, and nobody could open Offleash any more.
    check_screen()?;

    let app_id = app_id(&env::current_exe()?);
    application().with_assets(Icons).run(move |cx| {
        let screen = ScreenThread::begin();
        cx.on_app_quit(move |_| {
            let _ = &screen;
            async {}
        })
        .detach();
        // Before the first window, or the system doesn't know whose notifications they are.
        cx.set_app_identity(&app_id, &t!("app.name"));
        init(cx);
        theme::apply(cx);
        review::bind_keys(cx);
        shell::bind_keys(cx);

        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(t!("app.name").to_string().into()),
                ..Default::default()
            }),
            app_id: Some(app_id),
            ..Default::default()
        };
        let failures = data_folder.clone();
        let opening = open_window(options, cx, |window, cx| {
            // A debug build is only for trying things out.
            let installation = Installation::find().filter(|_| !cfg!(debug_assertions));
            cx.new(|cx| Shell::new(lock, data_folder.into(), installation, window, cx))
        });
        cx.spawn(async move |_| {
            if let Err(error) = opening.await {
                eprintln!("offleash: {error}");
                keep_failure(&failures, &error);
                // Going on would keep every later start from opening a window.
                exit(1);
            }
        })
        .detach();
    });
    finish_last_work(LONGEST_LAST_WORK);
    Ok(())
}

#[cfg(test)]
mod tests {
    use rust_i18n::t;

    #[test]
    fn text_comes_from_the_text_file() {
        assert_eq!(t!("inbox.empty"), "No worktrees yet");
    }
}
