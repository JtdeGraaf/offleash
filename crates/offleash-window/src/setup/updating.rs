//! Tells about a newer version, and installs it when the user asks for it.

use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::{Context, Entity, IntoElement, SharedString, Styled as _, Task};
use offleash_core::installing::refresh_guide;
use offleash_core::settings::Settings;
use offleash_core::updates::{
    LeftToDo, Release, current_version, find_newer, install, remove_old_programs,
};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::setup::{RestartAsked, Setup, show_pop_up};

const SECONDS_PER_HOUR: u64 = 60 * 60;

pub enum Update {
    /// Nothing newer, or the user wants it later.
    None,
    Found(Release),
    Installing(Release),
    Failed(Release, SharedString),
    /// This window still runs the old version.
    Installed(Release, LeftToDo),
}

impl Update {
    /// What is worth reading again later.
    fn text(&self) -> Option<String> {
        match self {
            Self::None | Self::Installing(_) => None,
            Self::Found(release) => {
                Some(t!("setup.update_found", version = release.version).to_string())
            }
            Self::Failed(release, reason) => {
                let version = &release.version;
                let text = t!("setup.update_failed", version = version, reason = reason);
                Some(text.to_string())
            }
            Self::Installed(release, left) => Some(text_after_update(release, *left)),
        }
    }
}

impl Setup {
    pub(super) fn keep_looking_for_updates(&self, cx: &mut Context<Self>) -> Task<()> {
        let (settings, installation) = (self.settings.clone(), self.installation.clone());
        cx.spawn(async move |setup, cx| {
            let tidying = run_in_background(cx, move || {
                remove_old_programs(&installation.program);
                // The next start tries it again.
                let _ = refresh_guide(&installation);
            });
            tidying.await;
            loop {
                let settings = settings.clone();
                let looking = run_in_background(cx, move || {
                    // The inbox tells about a mistake in the settings.
                    let settings = settings.read().ok()?;
                    Some((look(&settings), settings.updates.every_hours))
                });
                let Some((found, hours)) = looking.await else {
                    return;
                };
                let told = setup.update(cx, |setup, cx| setup.tell_about(found, cx));
                if told.is_err() {
                    return;
                }
                let pause = Duration::from_secs(hours * SECONDS_PER_HOUR);
                cx.background_executor().timer(pause).await;
            }
        })
    }

    /// After the user turned it on or off.
    pub(super) fn look_for_updates_again(&mut self, is_on: bool, cx: &mut Context<Self>) {
        self._looking_for_updates = self.keep_looking_for_updates(cx);
        if !is_on {
            self.newer = None;
            if matches!(self.update, Update::Found(_) | Update::Failed(..)) {
                self.update = Update::None;
            }
        }
        cx.notify();
    }

    fn tell_about(&mut self, found: Option<Release>, cx: &mut Context<Self>) {
        let Some(release) = found else {
            return;
        };
        self.newer = Some(release.clone());
        let is_busy = matches!(self.update, Update::Installing(_) | Update::Installed(..));
        if !is_busy && self.later.as_ref() != Some(&release.version) {
            self.tell_update(Update::Found(release), cx);
        }
        cx.notify();
    }

    fn tell_update(&mut self, update: Update, cx: &mut Context<Self>) {
        if let Some(text) = update.text() {
            self.remember(text, cx);
        }
        self.update = update;
        cx.notify();
    }

    /// Null when this is the newest version, as far as known.
    pub fn show_outdated(&self, setup: &Entity<Self>) -> Option<impl IntoElement + use<>> {
        let newer = self.newer.clone()?;
        let setup = setup.clone();
        let text = t!("setup.outdated", version = current_version());
        let hint = t!("setup.update_found", version = newer.version);
        let button = Button::new("outdated")
            .warning()
            .outline()
            .xsmall()
            .label(text.to_string())
            .tooltip(hint.to_string())
            .on_click(move |_, _, cx| setup.update(cx, |setup, cx| setup.offer_again(&newer, cx)));
        Some(button)
    }

    fn offer_again(&mut self, release: &Release, cx: &mut Context<Self>) {
        if matches!(self.update, Update::None) {
            self.update = Update::Found(release.clone());
            cx.notify();
        }
    }

    fn update_later(&mut self, release: &Release, cx: &mut Context<Self>) {
        self.later = Some(release.version.clone());
        self.update = Update::None;
        cx.notify();
    }

    fn install(&mut self, release: Release, cx: &mut Context<Self>) {
        self.update = Update::Installing(release.clone());
        cx.notify();
        let (new, installation) = (release.clone(), self.installation.clone());
        let installing = run_in_background(cx, move || install(&new, &installation));
        cx.spawn(async move |setup, cx| {
            let installed = installing.await;
            // The window can be closed in the meantime.
            let _ = setup.update(cx, |setup, cx| {
                let told = match installed {
                    Ok(left) => {
                        // Otherwise the user reads first what is left to do.
                        if left == LeftToDo::default() {
                            setup.restart(cx);
                        }
                        Update::Installed(release, left)
                    }
                    Err(error) => Update::Failed(release, error.text().into()),
                };
                setup.tell_update(told, cx);
            });
        })
        .detach();
    }

    fn restart(&self, cx: &mut Context<Self>) {
        cx.emit(RestartAsked(self.installation.program.clone()));
    }

    pub(super) fn show_update(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let text = match &self.update {
            Update::Installing(release) => {
                Label::new(t!("setup.updating", version = release.version).to_string())
            }
            update => Label::new(update.text()?),
        };
        let (text, buttons) = match &self.update {
            Update::None => return None,
            Update::Found(release) => (text, offer(release, &t!("setup.update"), cx)),
            Update::Installing(_) => (text, Vec::new()),
            Update::Failed(release, _) => {
                let text = text.text_color(cx.theme().danger);
                (text, offer(release, &t!("setup.try_again"), cx))
            }
            Update::Installed(release, _) => {
                let restart = Button::new("restart")
                    .primary()
                    .small()
                    .label(t!("setup.restart").to_string())
                    .on_click(cx.listener(|setup, _, _, cx| setup.restart(cx)));
                (text, vec![restart, show_news(release)])
            }
        };
        Some(show_pop_up(text, buttons, cx))
    }
}

/// Without internet there is nothing to tell. The next time comes by itself.
fn look(settings: &Settings) -> Option<Release> {
    let updates = &settings.updates;
    if !updates.check {
        return None;
    }
    find_newer(&updates.source, &current_version()).ok()?
}

fn offer(release: &Release, install: &str, cx: &Context<Setup>) -> Vec<Button> {
    let (now, later) = (release.clone(), release.clone());
    let install = Button::new("install-update")
        .primary()
        .small()
        .label(install.to_owned())
        .on_click(cx.listener(move |setup, _, _, cx| setup.install(now.clone(), cx)));
    let later = Button::new("update-later")
        .ghost()
        .small()
        .label(t!("setup.later").to_string())
        .on_click(cx.listener(move |setup, _, _, cx| setup.update_later(&later, cx)));
    vec![install, show_news(release), later]
}

fn show_news(release: &Release) -> Button {
    let page = release.page.clone();
    Button::new("news")
        .ghost()
        .small()
        .label(t!("setup.news").to_string())
        .on_click(move |_, _, cx| cx.open_url(&page))
}

fn text_after_update(release: &Release, left: LeftToDo) -> String {
    let mut texts = vec![t!("setup.updated", version = release.version)];
    if left.skill {
        texts.push(t!("setup.skill_left"));
    }
    if left.hooks {
        texts.push(t!("setup.hooks_left"));
    }
    texts.join(" ")
}
