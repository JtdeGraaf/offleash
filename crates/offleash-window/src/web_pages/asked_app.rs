//! What to run for the pages: the app, and what the settings say about it now.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{App, Context, Div, ParentElement as _, Styled as _, div};
use offleash_core::look::Source;
use offleash_core::running::progress::{Sides, Step, Working};
use offleash_core::settings::{RenderingSettings, SettingsFile, WebApp};
use offleash_core::trust::Trust;
use offleash_core::web_apps::{
    AppInReview, OtherBrowser, UsedBy, WebApps, find_web_apps, look_at, steps_of,
};
use rust_i18n::t;

use crate::following::Following;
use crate::web_pages::WebPages;
use crate::web_pages::deployed::with_chosen_code;
use crate::web_pages::pictures::PageWork;

/// Goes to the thread of the apps, and comes back with the settings that were used.
#[derive(Clone)]
pub(super) struct AskedApp {
    pub(super) source: Source,
    /// As it runs in this review.
    pub(super) app: WebApp,
    /// As in the settings.
    saved: WebApp,
    runs_code: Sides<bool>,
    pub(super) settings: RenderingSettings,
    allowed: Option<Trust>,
    pub(super) used_by: UsedBy,
    pub(super) working: Working,
}

impl AskedApp {
    /// The user or an AI tool can have changed them after the review opened. A mistake in them changes nothing.
    pub(super) fn read_settings_again(mut self) -> Self {
        let file = SettingsFile::in_folder(&self.source.data_folder);
        if let Ok(settings) = file.read() {
            let rendering = settings.rendering;
            let apps = find_web_apps(&self.source.root, &rendering.web).unwrap_or_default();
            let same = apps.into_iter().find(|app| app.folder == self.app.folder);
            if let Some(app) = same {
                self.app = with_chosen_code(&app, &self.runs_code);
                self.saved = app;
                self.settings = rendering;
            }
        }
        self
    }

    pub(super) fn review(&self) -> AppInReview<'_> {
        AppInReview {
            code: self.source.compared(),
            app: &self.app,
            used_by: self.used_by,
            settings: &self.settings.web,
            limits: self.settings.limits(),
            allowed: self.allowed,
            working: &self.working,
        }
    }
}

impl WebPages {
    /// Null without an app.
    pub(super) fn ask_app(&mut self, cx: &App) -> Option<AskedApp> {
        let saved = self.app.clone()?;
        let working = Working::default();
        self.works.retain(Working::is_shared);
        self.works.push(working.clone());
        let programs = self.programs.read(cx);
        Some(AskedApp {
            source: self.source.clone(),
            app: with_chosen_code(&saved, &self.runs_code),
            saved,
            runs_code: self.runs_code.clone(),
            settings: programs.settings.clone(),
            allowed: programs.allowed,
            used_by: self.used_by,
            working,
        })
    }

    /// What was used is also what is shown.
    pub(super) fn remember_app(
        &mut self,
        asked: AskedApp,
        other_browser: Option<OtherBrowser>,
        cx: &mut Context<Self>,
    ) {
        self.app = Some(asked.saved);
        self.other_browser = other_browser;
        self.programs
            .update(cx, |programs, _| programs.settings = asked.settings);
    }

    /// Null when the first browser of the settings works.
    pub(super) fn tell_other_browser(&self, cx: &App) -> Option<Div> {
        let OtherBrowser {
            wanted,
            used,
            reason,
        } = self.other_browser.as_ref()?;
        let text = t!(
            "pages.other_browser",
            wanted = wanted,
            used = used,
            reason = reason
        );
        let warning = div().whitespace_normal().text_color(cx.theme().warning);
        Some(warning.child(text.to_string()))
    }

    /// Makes the pictures again with the first browser. Null when that one is used.
    pub(super) fn show_way_to_first_browser(&self, cx: &Context<Self>) -> Option<Button> {
        let wanted = &self.other_browser.as_ref()?.wanted;
        let button = Button::new("try first browser").link().xsmall();
        let button = button.label(t!("pages.try_again_with", browser = wanted).to_string());
        Some(button.on_click(cx.listener(|pages, _, _, cx| {
            drop(pages.running.run(WebApps::try_all_browsers_again));
            pages.work_on_pages(PageWork::Pictures, cx);
        })))
    }
}

/// `last` is what comes after starting the app.
pub(super) fn follow_app(
    working: Working,
    app: &WebApp,
    last: &[Step],
    most_lines: usize,
    cx: &mut Context<Following>,
) -> Following {
    let steps = steps_of(app, last);
    let (app, looked_at) = (app.clone(), working.clone());
    let look = move || look_at(&app, &looked_at, most_lines);
    Following::new(working, steps, look, cx)
}
