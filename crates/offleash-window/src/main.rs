// Release builds open without a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod inbox;
mod theme;

use gpui_kit::{
    AppContext as _, TaskExt as _, TitlebarOptions, WindowOptions, application, assets, init,
    open_window,
};
use rust_i18n::t;

use crate::inbox::Inbox;

rust_i18n::i18n!("locales", fallback = "en");

fn main() {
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
        open_window(options, cx, |_, cx| cx.new(|_| Inbox)).detach_and_log_err(cx);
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
