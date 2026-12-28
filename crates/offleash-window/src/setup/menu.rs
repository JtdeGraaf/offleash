//! The gear in the tab bar, with the settings that are only on or off. The others are in the file.

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, IconName, Selectable as _, Sizable as _};
use gpui_kit::{
    Anchor, App, Context, Entity, IntoElement, ParentElement as _, SharedString, Styled as _, Task,
    div,
};
use offleash_core::settings::{Settings, SettingsError, SettingsFile};
use offleash_core::web_apps::{FoundBrowser, find_browsers};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::setup::{Setup, WebAppsAsked};

#[derive(Default)]
pub(super) struct Menu {
    /// Null until the menu is open.
    settings: Option<Settings>,
    /// Those on this PC.
    browsers: Vec<FoundBrowser>,
    /// Why they can't be read or saved.
    problem: Option<SharedString>,
    is_open: bool,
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
    pub fn show_settings(setup: &Entity<Self>, cx: &App) -> impl IntoElement + use<> {
        let is_open = setup.read(cx).menu.is_open;
        let (setup, opened) = (setup.clone(), setup.clone());
        let gear = Button::new("settings")
            .ghost()
            .small()
            .icon(IconName::Settings)
            .tooltip(t!("settings.title").to_string());
        Popover::new("settings-menu")
            .anchor(Anchor::TopRight)
            .trigger(gear)
            .open(is_open)
            .on_open_change(move |is_open, _, cx| {
                opened.update(cx, |setup, cx| {
                    setup.menu.is_open = *is_open;
                    cx.notify();
                    if *is_open {
                        // The user can have changed the file.
                        setup.change_settings(|_| Ok(()), cx).detach();
                    }
                });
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
        let changing = run_in_background(cx, move || {
            change(&file)?;
            let settings = file.read()?;
            let browsers = find_browsers(&settings.rendering.web);
            Ok::<_, SettingsError>((settings, browsers))
        });
        cx.spawn(async move |setup, cx| {
            let changed = changing.await;
            let is_changed = changed.is_ok();
            // The window can be closed in the meantime.
            let _ = setup.update(cx, |setup, cx| {
                match changed {
                    Ok((settings, browsers)) => {
                        setup.menu = Menu {
                            settings: Some(settings),
                            browsers,
                            problem: None,
                            is_open: setup.menu.is_open,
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
    let browsers = settings.filter(|_| menu.browsers.len() > 1);
    let browsers = browsers.map(|settings| {
        let chosen = &settings.rendering.web.first_browser;
        show_browsers(&menu.browsers, chosen, setup, cx)
    });
    let problem = menu.problem.clone();
    let problem = problem.map(|text| Label::new(text).text_color(cx.theme().danger));
    let opening = setup.clone();
    let web_apps = Button::new("open web apps")
        .small()
        .label(t!("web_apps.title").to_string())
        .tooltip(t!("settings.web_apps_hint").to_string())
        .on_click(move |_, _, cx| {
            opening.update(cx, |setup, cx| {
                // It would lie over the list.
                setup.menu.is_open = false;
                cx.emit(WebAppsAsked);
                cx.notify();
            });
        });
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
        .children(browsers)
        .children(trusted)
        .child(div().flex().gap_2().child(web_apps).child(all))
}

/// Which one shows the pages of web apps. `chosen` is as in the settings.
fn show_browsers(
    browsers: &[FoundBrowser],
    chosen: &str,
    setup: &Entity<Setup>,
    cx: &App,
) -> impl IntoElement + use<> {
    let written: Vec<_> = browsers.iter().map(|one| one.written.clone()).collect();
    let is_known = written.iter().any(|one| one == chosen);
    let any = Button::new("any browser").label(t!("settings.any_browser").to_string());
    let buttons = browsers.iter().map(|browser| {
        let button = Button::new(SharedString::from(format!("browser {}", browser.name)));
        let button = button.label(browser.name.clone());
        button.selected(browser.written == chosen)
    });
    let setup = setup.clone();
    let choose = ButtonGroup::new("browsers")
        .outline()
        .small()
        .child(any.selected(!is_known))
        .children(buttons)
        .on_click(move |clicked: &Vec<usize>, _, cx| {
            let Some(place) = clicked.first() else {
                return;
            };
            // The first button is for any of them.
            let browser = place.checked_sub(1).map(|place| written[place].clone());
            let browser = browser.unwrap_or_default();
            setup.update(cx, |setup, cx| {
                let change = move |file: &SettingsFile| file.set_first_browser(&browser);
                setup.change_settings(change, cx).detach();
            });
        });
    let hint = div()
        .text_color(cx.theme().muted_foreground)
        .child(t!("settings.browser_hint").to_string());
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(t!("settings.browser").to_string())
        .child(hint)
        .child(div().flex().child(choose))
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
