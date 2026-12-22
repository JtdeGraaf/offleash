// Release builds open without a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod comments;
mod inbox;
mod peek;
mod review;
mod theme;

use std::env;
use std::path::PathBuf;

use gpui_kit::{
    AppContext as _, TaskExt as _, TitlebarOptions, WindowOptions, application, assets, init,
    open_window,
};
use rust_i18n::t;

use crate::inbox::Inbox;
use crate::review::Review;

rust_i18n::i18n!("locales", fallback = "en");

const USAGE: &str = "usage: offleash [<worktree folder> <base branch or commit>]";

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let reviewed = match arguments.as_slice() {
        [] => None,
        [folder, base] => Some((PathBuf::from(folder), base.clone())),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };

    application().with_assets(assets::Assets).run(|cx| {
        init(cx);
        theme::apply(cx);

        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(t!("app.name").to_string().into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        match reviewed {
            None => open_window(options, cx, |_, cx| cx.new(|_| Inbox)).detach_and_log_err(cx),
            Some((folder, base)) => open_window(options, cx, |_, cx| {
                cx.new(|cx| Review::open(folder, base, cx))
            })
            .detach_and_log_err(cx),
        }
    });
}

#[cfg(test)]
mod tests {
    use rust_i18n::t;

    #[test]
    fn text_comes_from_the_text_file() {
        assert_eq!(t!("inbox.empty"), "No worktrees yet");
    }
}
