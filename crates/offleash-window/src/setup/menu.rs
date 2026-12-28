//! The gear in the tab bar, with the settings that are only on or off. The others are in the file.

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    Anchor, App, Context, Entity, IntoElement, ParentElement as _, SharedString, Styled as _, Task,
    div,
};
use offleash_core::settings::{Settings, SettingsError, SettingsFile};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::setup::Setup;

#[derive(Default)]
pub(super) struct Menu {
    /// Null until the menu is open.
    settings: Option<Settings>,
    /// Why they can't be read or saved.
    problem: Option<SharedString>,
}

/// One that is only on or off.
#[derive(Clone, Copy)]
enum Choice {
    CheckForUpdates,
    ShowNotifications,
    AskForExplanations,
}

impl Choice {
    const ALL: [Self; 3] = [
        Self::AskForExplanations,
        Self::CheckForUpdates,
        Self::ShowNotifications,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::CheckForUpdates => "check-for-updates",
            Self::ShowNotifications => "show-notifications",
            Self::AskForExplanations => "ask-for-explanations",
        }
    }

    fn text(self) -> String {
        match self {
            Self::CheckForUpdates => t!("settings.check_for_updates").to_string(),
            Self::ShowNotifications => t!("settings.show_notifications").to_string(),
            Self::AskForExplanations => t!("settings.ask_for_explanations").to_string(),
        }
    }

    fn hint(self) -> String {
        match self {
            Self::CheckForUpdates => t!("settings.check_for_updates_hint").to_string(),
            Self::ShowNotifications => t!("settings.show_notifications_hint").to_string(),
            Self::AskForExplanations => t!("settings.ask_for_explanations_hint").to_string(),
        }
    }

    fn is_on(self, settings: &Settings) -> bool {
        match self {
            Self::CheckForUpdates => settings.updates.check,
            Self::ShowNotifications => settings.notifications.show,
            Self::AskForExplanations => settings.explanations.ask,
        }
    }

    fn save(self, file: &SettingsFile, is_on: bool) -> Result<(), SettingsError> {
        match self {
            Self::CheckForUpdates => file.set_check_for_updates(is_on),
            Self::ShowNotifications => file.set_show_notifications(is_on),
            Self::AskForExplanations => file.set_ask_for_explanations(is_on),
        }
    }
}

impl Setup {
    pub fn show_settings(setup: &Entity<Self>) -> impl IntoElement + use<> {
        let (setup, opened) = (setup.clone(), setup.clone());
        let gear = Button::new("settings")
            .ghost()
            .small()
            .icon(IconName::Settings)
            .tooltip(t!("settings.title").to_string());
        Popover::new("settings-menu")
            .anchor(Anchor::TopRight)
            .trigger(gear)
            .on_open_change(move |is_open, _, cx| {
                if *is_open {
                    // The user can have changed the file.
                    opened.update(cx, |setup, cx| {
                        setup.change_settings(|_| Ok(()), cx).detach()
                    });
                }
            })
            .content(move |_, _, cx| show_menu(&setup, cx))
    }

    /// Reads them again after the change. False when that failed, and then the menu says why.
    fn change_settings(
        &self,
        change: impl FnOnce(&SettingsFile) -> Result<(), SettingsError> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let file = self.settings.clone();
        let changing = run_in_background(cx, move || change(&file).and_then(|()| file.read()));
        cx.spawn(async move |setup, cx| {
            let changed = changing.await;
            let is_changed = changed.is_ok();
            // The window can be closed in the meantime.
            let _ = setup.update(cx, |setup, cx| {
                match changed {
                    Ok(settings) => {
                        setup.menu = Menu {
                            settings: Some(settings),
                            problem: None,
                        }
                    }
                    Err(error) => setup.menu.problem = Some(error.text().into()),
                }
                cx.notify();
            });
            is_changed
        })
    }

    fn choose(&mut self, choice: Choice, is_on: bool, cx: &mut Context<Self>) {
        let changing = self.change_settings(move |file| choice.save(file, is_on), cx);
        cx.spawn(async move |setup, cx| {
            if !changing.await {
                return;
            }
            let _ = setup.update(cx, |setup, cx| match choice {
                Choice::CheckForUpdates => setup.look_for_updates_again(is_on, cx),
                // The next one looks at the settings itself.
                Choice::ShowNotifications | Choice::AskForExplanations => {}
            });
        })
        .detach();
    }

    fn open_settings_file(&self, cx: &mut Context<Self>) {
        let file = self.settings.clone();
        let making = run_in_background(cx, move || file.make_file().map(ToOwned::to_owned));
        cx.spawn(async move |setup, cx| {
            let made = making.await;
            let _ = setup.update(cx, |setup, cx| match made {
                Ok(file) => cx.open_with_system(&file),
                Err(error) => {
                    setup.menu.problem = Some(error.text().into());
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

fn show_menu(setup: &Entity<Setup>, cx: &App) -> impl IntoElement + use<> {
    let menu = &setup.read(cx).menu;
    let settings = menu.settings.as_ref();
    let choices = settings.map(|settings| {
        Choice::ALL.map(|choice| show_choice(choice, choice.is_on(settings), setup, cx))
    });
    let trusted = settings.map(|settings| settings.rendering.trusted_repositories.as_slice());
    let trusted = trusted.filter(|folders| !folders.is_empty());
    let trusted = trusted.map(|folders| show_trusted(folders, setup, cx));
    let problem = menu.problem.clone();
    let problem = problem.map(|text| Label::new(text).text_color(cx.theme().danger));
    let setup = setup.clone();
    let all = Button::new("open-settings-file")
        .small()
        .label(t!("settings.open_file").to_string())
        .tooltip(t!("settings.open_file_hint").to_string())
        .on_click(move |_, _, cx| setup.update(cx, |setup, cx| setup.open_settings_file(cx)));
    div()
        .flex()
        .flex_col()
        .w_96()
        .gap_3()
        .children(problem)
        .children(choices.into_iter().flatten())
        .children(trusted)
        .child(div().flex().child(all))
}

/// The repositories whose files other programs may open.
fn show_trusted(folders: &[PathBuf], setup: &Entity<Setup>, cx: &App) -> impl IntoElement + use<> {
    let rows = folders.iter().enumerate().map(|(number, folder)| {
        let (setup, repository) = (setup.clone(), folder.clone());
        let take_back = Button::new(("take-back-trust", number))
            .outline()
            .small()
            .label(t!("settings.take_back").to_string())
            .on_click(move |_, _, cx| {
                let repository = repository.clone();
                setup.update(cx, |setup, cx| {
                    let change = move |file: &SettingsFile| file.stop_trusting(&repository);
                    setup.change_settings(change, cx).detach();
                });
            });
        let path = folder.display().to_string();
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(div().flex_1().min_w_0().truncate().child(path))
            .child(div().flex_none().child(take_back))
    });
    let hint = div()
        .text_color(cx.theme().muted_foreground)
        .child(t!("settings.trusted_hint").to_string());
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(t!("settings.trusted").to_string())
        .child(hint)
        .children(rows)
}

fn show_choice(
    choice: Choice,
    is_on: bool,
    setup: &Entity<Setup>,
    cx: &App,
) -> impl IntoElement + use<> {
    let setup = setup.clone();
    let switch = Switch::new(choice.id())
        .small()
        .checked(is_on)
        .accessibility_label(choice.text())
        .on_change(move |&is_on, _, cx| {
            setup.update(cx, |setup, cx| setup.choose(choice, is_on, cx));
        });
    let hint = div()
        .text_color(cx.theme().muted_foreground)
        .child(choice.hint());
    let text = div().flex_1().min_w_0().child(choice.text()).child(hint);
    div()
        .flex()
        .gap_3()
        .child(text)
        .child(div().flex_none().child(switch))
}
