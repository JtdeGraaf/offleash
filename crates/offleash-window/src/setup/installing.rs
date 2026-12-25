//! Offers to install a program that was only unpacked, and gives the user what to tell Claude after that.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::{ClipboardItem, Context, IntoElement, SharedString, Styled as _};
use offleash_core::installing::install_here;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::setup::{Setup, show_pop_up};

pub enum Install {
    /// Nothing to ask or tell.
    Quiet,
    Offered,
    Running,
    Done,
    /// The user has the text for Claude.
    Copied,
    Failed(SharedString),
}

impl Setup {
    pub(super) fn tell_install(&mut self, install: Install, cx: &mut Context<Self>) {
        self.install = install;
        if let Some(text) = self.install_text() {
            self.remember(text, cx);
        }
        cx.notify();
    }

    fn install_here(&mut self, cx: &mut Context<Self>) {
        self.tell_install(Install::Running, cx);
        let current = self.installation.clone();
        let installing = run_in_background(cx, move || install_here(&current));
        cx.spawn(async move |setup, cx| {
            let installed = installing.await;
            // The window can be closed in the meantime.
            let _ = setup.update(cx, |setup, cx| {
                let told = match installed {
                    Ok(installed) => {
                        // An update has to replace that one from now on.
                        setup.installation = installed;
                        Install::Done
                    }
                    Err(reason) => {
                        let text = t!("setup.install_failed", reason = reason);
                        Install::Failed(text.to_string().into())
                    }
                };
                setup.tell_install(told, cx);
            });
        })
        .detach();
    }

    /// What is worth reading again later.
    fn install_text(&self) -> Option<String> {
        let folder = self.installation.folder.display();
        match &self.install {
            Install::Quiet | Install::Running | Install::Copied => None,
            Install::Offered => Some(t!("setup.offer_install", folder = folder).to_string()),
            Install::Done => Some(t!("setup.installed").to_string()),
            Install::Failed(problem) => Some(problem.to_string()),
        }
    }

    fn copy_prompt(&mut self, cx: &mut Context<Self>) {
        let folder = self.installation.folder.display();
        let prompt = t!("setup.connect_prompt", folder = folder).to_string();
        // To copy it once more from the history.
        self.remember(prompt.clone(), cx);
        cx.write_to_clipboard(ClipboardItem::new_string(prompt));
        self.tell_install(Install::Copied, cx);
    }

    pub(super) fn show_install(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let close = || {
            Button::new("close-install")
                .ghost()
                .small()
                .label(t!("setup.close").to_string())
                .on_click(cx.listener(|setup, _, _, cx| setup.tell_install(Install::Quiet, cx)))
        };
        let (text, buttons) = match &self.install {
            Install::Quiet => return None,
            Install::Offered => {
                let install = Button::new("install")
                    .primary()
                    .small()
                    .label(t!("setup.install").to_string())
                    .on_click(cx.listener(|setup, _, _, cx| setup.install_here(cx)));
                let decline = Button::new("no-install")
                    .ghost()
                    .small()
                    .label(t!("setup.no_thanks").to_string())
                    .on_click(cx.listener(|setup, _, _, cx| {
                        setup.tell_install(Install::Quiet, cx);
                        setup.never_offer_again(cx);
                    }));
                let folder = self.installation.folder.display();
                let text = t!("setup.offer_install", folder = folder).to_string();
                (Label::new(text), vec![install, decline])
            }
            Install::Running => (Label::new(t!("setup.installing").to_string()), Vec::new()),
            Install::Done => {
                let copy = Button::new("copy-prompt")
                    .primary()
                    .small()
                    .label(t!("setup.copy_prompt").to_string())
                    .on_click(cx.listener(|setup, _, _, cx| setup.copy_prompt(cx)));
                let text = t!("setup.installed").to_string();
                (Label::new(text), vec![copy, close()])
            }
            Install::Copied => (Label::new(t!("setup.copied").to_string()), vec![close()]),
            Install::Failed(problem) => {
                let text = Label::new(problem.clone()).text_color(cx.theme().danger);
                (text, vec![close()])
            }
        };
        Some(show_pop_up(text, buttons, cx))
    }
}
