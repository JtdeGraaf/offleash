// Release builds open without a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod inbox;

use gpui_kit::{
    AppContext as _, TaskExt as _, TitlebarOptions, WindowOptions, application, assets, init,
    open_window,
};

use crate::inbox::Inbox;

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);

        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Offleash".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        open_window(options, cx, |_, cx| cx.new(|_| Inbox)).detach_and_log_err(cx);
    });
}
