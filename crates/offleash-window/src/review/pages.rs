//! The pages of a web app on the start page of a review, before and now.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{App, Context, Div, Global, ParentElement as _, SharedString, Styled as _, div, px};
use offleash_core::look::Source;
use offleash_core::rendering::RenderingError;
use offleash_core::rendering::web::{PagesAnswer, WebApps, find_web_app};
use offleash_core::settings::WebApp;
use offleash_core::trust::Trust;
use rust_i18n::t;

use crate::background::{BackgroundStore, run_in_background};
use crate::error_text::ErrorText as _;
use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;
use crate::review::overview::show_section;
use crate::review::rendering::Pictures;
use crate::review::using_pages::UsedPages;

/// All reviews share them, because two of them can't use the same copy at the same time.
struct SharedWebApps(Rc<BackgroundStore<WebApps>>);

impl Global for SharedWebApps {}

pub(super) struct ShownPages {
    /// Null when the user set up no app for this repository, or until that is known.
    pub(super) app: Option<WebApp>,
    pub(super) running: Rc<BackgroundStore<WebApps>>,
    busy_with: Option<PageWork>,
    pub(super) shown: Shown,
    /// Null while the user only looks.
    pub(super) used: Option<UsedPages>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageWork {
    Pictures,
    SignIn,
}

pub(super) enum Shown {
    Nothing,
    /// With what the changes were when these were made.
    Pages(Vec<(String, Pictures)>, Vec<String>),
    Question(Trust),
    Problem(SharedString),
}

impl ShownPages {
    pub(super) fn new(source: &Source, cx: &mut App) -> Self {
        if !cx.has_global::<SharedWebApps>() {
            let apps = WebApps::new(source.data_folder.to_path_buf());
            let shared = Rc::new(BackgroundStore::new(apps, cx));
            cx.set_global(SharedWebApps(shared));
        }
        Self {
            app: None,
            running: cx.global::<SharedWebApps>().0.clone(),
            busy_with: None,
            shown: Shown::Nothing,
            used: None,
        }
    }

    pub(super) fn forget(&mut self, cx: &mut App) {
        if let Shown::Pages(pages, _) = std::mem::replace(&mut self.shown, Shown::Nothing) {
            pages
                .into_iter()
                .for_each(|(_, pictures)| pictures.forget(cx));
        }
    }

    /// The servers would go on after the review.
    pub(super) fn stop(&self) -> impl Future<Output = ()> + use<> {
        self.running.run(WebApps::stop)
    }
}

impl LoadedReview {
    pub(super) fn find_pages(live: &LiveChanges, cx: &mut Context<Self>) {
        let (root, settings) = (live.source.root.clone(), live.settings.rendering.clone());
        let finding = run_in_background(cx, move || find_web_app(&root, &settings));
        cx.spawn(async move |review, cx| {
            // Git tells about its problems elsewhere in the review.
            let Ok(Some(app)) = finding.await else {
                return;
            };
            let _ = review.update(cx, |review, cx| {
                review.pages.app = Some(app);
                cx.notify();
            });
        })
        .detach();
    }

    /// Null when there is no app to look at.
    pub(super) fn show_pages(&self, cx: &Context<Self>) -> Option<Div> {
        let app = self.pages.app.as_ref()?;
        let section = show_section(t!("pages.title").to_string(), cx);
        let quiet = cx.theme().muted_foreground;
        let work = |id: &'static str, text: String, work: PageWork| {
            Button::new(id)
                .link()
                .xsmall()
                .label(text)
                .on_click(cx.listener(move |review, _, _, cx| review.work_on_pages(work, cx)))
        };
        let make = |text: String| work("make pages", text, PageWork::Pictures);
        let sign_in = work("sign in", t!("pages.sign_in").to_string(), PageWork::SignIn);
        let links = div().flex().gap_4();
        let links = match self.pages.busy_with {
            Some(PageWork::Pictures) => links.text_color(quiet).child(t!("pages.busy").to_string()),
            Some(PageWork::SignIn) => links
                .text_color(quiet)
                .child(t!("pages.signing_in").to_string()),
            None => match &self.pages.shown {
                Shown::Nothing => {
                    let text = t!("pages.show", pages = app.pages.join(", "));
                    links.child(make(text.to_string()))
                }
                Shown::Question(_) => links,
                Shown::Pages(_, made_for) if made_for.iter().ne(self.patches()) => links
                    .child(make(t!("pages.changed").to_string()))
                    .child(sign_in),
                Shown::Pages(..) | Shown::Problem(_) => links
                    .child(make(t!("rendering.again").to_string()))
                    .child(sign_in),
            },
        };
        let shown = match &self.pages.shown {
            Shown::Nothing => div(),
            Shown::Question(trust) => {
                let commands = [&app.install, &app.start].map(|command| command.join(" "));
                let commands = commands.into_iter().filter(|command| !command.is_empty());
                let commands = commands.collect::<Vec<_>>().join(" · ");
                let text = match trust {
                    Trust::WorkOfOthers => t!("pages.work_of_others", commands = commands),
                    Trust::NotGiven | Trust::Given => t!("pages.not_trusted", commands = commands),
                };
                let no = cx.listener(|review, _, _, cx| {
                    review.pages.shown = Shown::Nothing;
                    cx.notify();
                });
                self.show_choices("pages", text.to_string(), *trust, no, cx)
            }
            Shown::Problem(reason) => div()
                .text_color(cx.theme().danger)
                .whitespace_normal()
                .child(reason.clone()),
            Shown::Pages(pages, _) => {
                let height = px(self.live.settings.rendering.shown_height as f32);
                let pages = pages.iter().map(|(page, pictures)| {
                    let used_page = page.clone();
                    let use_it = Button::new(SharedString::from(format!("use page {page}")))
                        .link()
                        .xsmall()
                        .label(t!("pages.use").to_string())
                        .on_click(cx.listener(move |review, _, window, cx| {
                            review.use_page(used_page.clone(), window, cx);
                        }));
                    let name = div().flex().items_center().gap_2();
                    let name = name.child(page.clone()).child(use_it);
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(name)
                        .child(pictures.show(height, cx))
                });
                div().flex().flex_col().gap_4().children(pages)
            }
        };
        Some(section.child(div().flex().flex_col().gap_2().child(shown).child(links)))
    }

    /// Only when the pages asked for that yes.
    pub(super) fn render_pages_after_yes(&mut self, cx: &mut Context<Self>) {
        if matches!(self.pages.shown, Shown::Question(_)) {
            self.pages.shown = Shown::Nothing;
            self.work_on_pages(PageWork::Pictures, cx);
        }
    }

    fn work_on_pages(&mut self, work: PageWork, cx: &mut Context<Self>) {
        let Some(app) = self.pages.app.clone() else {
            return;
        };
        self.pages.busy_with = Some(work);
        let (source, allowed) = (self.live.source.clone(), self.rendered.allowed);
        let settings = self.live.settings.rendering.clone();
        let made_for = self.patches().cloned().collect();
        let working = self.pages.running.run(move |apps| {
            let code = source.compared();
            if work == PageWork::SignIn
                && let Some(trust) = apps.sign_in(code, &app, &settings, allowed)?
            {
                return Ok(PagesAnswer::NeedsTrust(trust));
            }
            apps.render(code, &app, &settings, allowed)
        });
        cx.spawn(async move |review, cx| {
            let answer: Result<PagesAnswer, RenderingError> = working.await;
            let _ = review.update(cx, |review, cx| {
                review.pages.forget(cx);
                review.pages.busy_with = None;
                review.pages.shown = match answer {
                    Ok(PagesAnswer::Rendered(pages)) => {
                        let pages = pages.into_iter();
                        let pages = pages.map(|page| (page.page, page.rendered.into()));
                        Shown::Pages(pages.collect(), made_for)
                    }
                    Ok(PagesAnswer::NeedsTrust(trust)) => Shown::Question(trust),
                    Err(error) => Shown::Problem(error.text().into()),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn patches(&self) -> impl Iterator<Item = &String> {
        self.live.changes.files().iter().map(|change| &change.patch)
    }
}
