//! The bell in the tab bar, with everything that Offleash told in a pop-up.

use std::time::SystemTime;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::{
    Anchor, App, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
};
use offleash_core::messages::Message;
use rust_i18n::t;

use crate::setup::Setup;
use crate::time::text_for_age;

impl Setup {
    /// Reads what was told before this start.
    pub(super) fn read_history(&self, cx: &mut Context<Self>) {
        let reading = self.messages.run(|messages| messages.read().ok());
        self.take_history(reading, cx);
    }

    pub(super) fn remember(&self, text: String, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let saving = self.messages.run(move |messages| {
            // The inbox tells about a mistake in the settings, and a review about one in the database.
            let most = settings.read().ok()?.kept_messages;
            messages.add(&text, most).ok()
        });
        self.take_history(saving, cx);
    }

    fn take_history(
        &self,
        history: impl Future<Output = Option<Vec<Message>>> + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |setup, cx| {
            if let Some(history) = history.await {
                // The window can be closed in the meantime.
                let _ = setup.update(cx, |setup, cx| {
                    setup.history = history;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn show_bell(setup: &Entity<Self>) -> impl IntoElement + use<> {
        let setup = setup.clone();
        let bell = Button::new("messages")
            .ghost()
            .small()
            .icon(IconName::Bell)
            .tooltip(t!("setup.messages").to_string());
        Popover::new("message-history")
            .anchor(Anchor::TopRight)
            .trigger(bell)
            .content(move |_, _, cx| show_history(&setup.read(cx).history, cx))
    }
}

fn show_history(history: &[Message], cx: &App) -> impl IntoElement + use<> {
    let now = SystemTime::now();
    let messages = history.iter().enumerate().map(|(index, message)| {
        let text = message.text.clone();
        let copy = Button::new(("copy-message", index))
            .ghost()
            .xsmall()
            .icon(IconName::Copy)
            .tooltip(t!("setup.copy_message").to_string())
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            });
        let age = div()
            .text_color(cx.theme().muted_foreground)
            .child(text_for_age(Some(message.told_at), now));
        let text = div().flex_1().min_w_0().child(message.text.clone());
        div()
            .flex()
            .gap_2()
            .py_2()
            .child(text.child(age))
            .child(div().flex_none().child(copy))
    });
    let empty = history
        .is_empty()
        .then(|| t!("setup.no_messages").to_string());
    div()
        .id("message-list")
        .w_96()
        .max_h_96()
        .overflow_y_scroll()
        .children(empty)
        .children(messages)
}
