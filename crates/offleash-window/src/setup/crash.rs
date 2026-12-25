//! Tells about a crash the next time Offleash opens.

use std::path::Path;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::{Context, IntoElement};
use offleash_core::crashes::{find_new_crash, mark_crash_as_told};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::setup::{Setup, show_pop_up};

impl Setup {
    pub(super) fn look_for_crash(&self, cx: &mut Context<Self>) {
        let data_folder = self.data_folder.clone();
        let looking = run_in_background(cx, move || {
            find_new_crash(&data_folder)?;
            // When it can't get its other name, the user hears about it again.
            mark_crash_as_told(&data_folder).ok()
        });
        cx.spawn(async move |setup, cx| {
            if let Some(file) = looking.await {
                // The window can be closed in the meantime.
                let _ = setup.update(cx, |setup, cx| {
                    setup.remember(crash_text(&file), cx);
                    setup.crash = Some(file);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn show_crash(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let file = self.crash.clone()?;
        let text = Label::new(crash_text(&file));
        let show = Button::new("show-crash")
            .small()
            .label(t!("setup.show_crash").to_string())
            .on_click(move |_, _, cx| cx.reveal_path(&file));
        let close = Button::new("close-crash")
            .ghost()
            .small()
            .label(t!("setup.close").to_string())
            .on_click(cx.listener(|setup, _, _, cx| {
                setup.crash = None;
                cx.notify();
            }));
        Some(show_pop_up(text, vec![show, close], cx))
    }
}

fn crash_text(file: &Path) -> String {
    t!("setup.crashed", file = file.display()).to_string()
}
