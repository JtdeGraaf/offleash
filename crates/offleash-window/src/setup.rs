//! What Offleash asks and tells about itself, in pop-ups in the lower right.

mod crash;
mod history;
mod installing;
pub mod keys;
mod menu;
mod updating;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::{
    Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div,
};
use offleash_core::installation::Installation;
use offleash_core::messages::{Message, Messages};
use offleash_core::settings::SettingsFile;
use offleash_core::updates::Release;
use rust_i18n::t;
use semver::Version;

use crate::background::{BackgroundStore, run_in_background};
use crate::error_text::ErrorText as _;
use crate::setup::installing::Install;
use crate::setup::menu::Menu;
use crate::setup::updating::Update;

pub struct Setup {
    data_folder: Arc<Path>,
    installation: Installation,
    settings: SettingsFile,
    messages: BackgroundStore<Messages>,
    /// The newest first.
    history: Vec<Message>,
    /// What went wrong the last time.
    crash: Option<PathBuf>,
    install: Install,
    menu: Menu,
    start_menu: StartMenu,
    update: Update,
    /// Stays after its pop-up is closed.
    newer: Option<Release>,
    /// The user wants this one the next time Offleash opens.
    later: Option<Version>,
    _looking_for_updates: Task<()>,
}

/// To use the version that was just installed.
pub struct RestartAsked(pub PathBuf);

impl EventEmitter<RestartAsked> for Setup {}

/// To see all web apps that are set up.
pub struct WebAppsAsked;

impl EventEmitter<WebAppsAsked> for Setup {}

/// To see all notes of the user.
pub struct NotesAsked;

impl EventEmitter<NotesAsked> for Setup {}

enum StartMenu {
    /// Nothing to ask or tell.
    Quiet,
    Offered,
    Added,
    Failed(SharedString),
}

impl StartMenu {
    fn text(&self) -> Option<String> {
        match self {
            Self::Quiet => None,
            Self::Offered => Some(t!("setup.offer_start_menu").to_string()),
            Self::Added => Some(t!("setup.in_start_menu").to_string()),
            Self::Failed(problem) => Some(problem.to_string()),
        }
    }
}

impl Setup {
    pub fn new(installation: Installation, data_folder: Arc<Path>, cx: &mut Context<Self>) -> Self {
        let mut setup = Self {
            settings: SettingsFile::in_folder(&data_folder),
            messages: BackgroundStore::new(Messages::new(data_folder.clone()), cx),
            history: Vec::new(),
            data_folder,
            installation,
            crash: None,
            install: Install::Quiet,
            menu: Menu::default(),
            start_menu: StartMenu::Quiet,
            update: Update::None,
            newer: None,
            later: None,
            _looking_for_updates: Task::ready(()),
        };
        setup.read_history(cx);
        setup.look_for_crash(cx);
        setup.look_what_to_offer(cx);
        setup._looking_for_updates = setup.keep_looking_for_updates(cx);
        setup
    }

    fn look_what_to_offer(&self, cx: &mut Context<Self>) {
        let (installation, settings) = (self.installation.clone(), self.settings.clone());
        let looking = run_in_background(cx, move || {
            // The inbox tells about a mistake in the settings.
            let may_ask = settings.read().is_ok_and(|settings| settings.offer_setup);
            let needs_install = installation.needs_install();
            let is_missing = needs_install || !installation.is_in_start_menu();
            (may_ask && is_missing).then_some(needs_install)
        });
        cx.spawn(async move |setup, cx| {
            let Some(needs_install) = looking.await else {
                return;
            };
            // The window can be closed in the meantime.
            let _ = setup.update(cx, |setup, cx| {
                if needs_install {
                    setup.tell_install(Install::Offered, cx);
                } else {
                    setup.tell(StartMenu::Offered, cx);
                }
            });
        })
        .detach();
    }

    fn tell(&mut self, start_menu: StartMenu, cx: &mut Context<Self>) {
        self.start_menu = start_menu;
        if let Some(text) = self.start_menu.text() {
            self.remember(text, cx);
        }
        cx.notify();
    }

    fn add_to_start_menu(&mut self, cx: &mut Context<Self>) {
        let installation = self.installation.clone();
        let adding = run_in_background(cx, move || installation.add_to_start_menu());
        cx.spawn(async move |setup, cx| {
            let told = match adding.await {
                Ok(()) => StartMenu::Added,
                Err(reason) => {
                    let text = t!("setup.start_menu_failed", reason = reason);
                    StartMenu::Failed(text.to_string().into())
                }
            };
            let _ = setup.update(cx, |setup, cx| setup.tell(told, cx));
        })
        .detach();
    }

    fn never_offer_again(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let saving = run_in_background(cx, move || settings.set_offer_setup(false));
        cx.spawn(async move |setup, cx| {
            if let Err(error) = saving.await {
                let text = t!("setup.not_saved", reason = error.text());
                let told = StartMenu::Failed(text.to_string().into());
                let _ = setup.update(cx, |setup, cx| setup.tell(told, cx));
            }
        })
        .detach();
    }

    fn show_start_menu(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let close = || {
            Button::new("close-setup")
                .ghost()
                .small()
                .label(t!("setup.close").to_string())
                .on_click(cx.listener(|setup, _, _, cx| setup.tell(StartMenu::Quiet, cx)))
        };
        let text = Label::new(self.start_menu.text()?);
        let (text, buttons) = match &self.start_menu {
            StartMenu::Quiet => return None,
            StartMenu::Offered => {
                let add = Button::new("add-to-start-menu")
                    .primary()
                    .small()
                    .label(t!("setup.add_to_start_menu").to_string())
                    .on_click(cx.listener(|setup, _, _, cx| setup.add_to_start_menu(cx)));
                let decline = Button::new("no-start-menu")
                    .ghost()
                    .small()
                    .label(t!("setup.no_thanks").to_string())
                    .on_click(cx.listener(|setup, _, _, cx| {
                        setup.tell(StartMenu::Quiet, cx);
                        setup.never_offer_again(cx);
                    }));
                (text, vec![add, decline])
            }
            StartMenu::Added => (text, vec![close()]),
            StartMenu::Failed(_) => (text.text_color(cx.theme().danger), vec![close()]),
        };
        Some(show_pop_up(text, buttons, cx))
    }
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .bottom_4()
            .right_4()
            .flex()
            .flex_col()
            .items_end()
            .gap_2()
            .children(self.show_crash(cx))
            .children(self.show_update(cx))
            .children(self.show_install(cx))
            .children(self.show_start_menu(cx))
    }
}

fn show_pop_up(text: Label, buttons: Vec<Button>, cx: &Context<Setup>) -> impl IntoElement + use<> {
    let buttons = (!buttons.is_empty()).then(|| {
        div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .children(buttons)
    });
    div()
        // A click on it is not for what is behind it.
        .occlude()
        .flex()
        .flex_col()
        .w_96()
        .gap_3()
        .p_3()
        .bg(cx.theme().popover)
        .text_color(cx.theme().popover_foreground)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .shadow_lg()
        .child(text)
        .children(buttons)
}
