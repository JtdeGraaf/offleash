//! The pages of a web app on the start page of a review, before and now.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    App, ClickEvent, Context, Div, Global, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use offleash_core::look::Source;
use offleash_core::running::RunningError;
use offleash_core::settings::WebApp;
use offleash_core::trust::Trust;
use offleash_core::web_apps::{
    AppInReview, PageProblem, PagesAnswer, RenderedPage, Sides, UsedBy, WebApps, find_web_app,
};
use rust_i18n::t;

use crate::background::{BackgroundStore, run_in_background};
use crate::error_text::ErrorText as _;
use crate::other_programs::show_choices;
use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;
use crate::review::using_pages::UsedPages;
use crate::sections::show_section_with;
use crate::side_by_side::Pictures;

/// All reviews share them, because two of them can't use the same copy at the same time.
struct SharedWebApps(Rc<BackgroundStore<WebApps>>);

impl Global for SharedWebApps {}

pub(super) struct ShownPages {
    /// Null when the user set up no app for this repository, or until that is known.
    pub(super) app: Option<WebApp>,
    pub(super) running: Rc<BackgroundStore<WebApps>>,
    /// How the apps know this review.
    pub(super) used_by: UsedBy,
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
    Pages(Vec<ShownPage>, Vec<String>),
    Question(Trust),
    Problem(SharedString),
}

pub(super) struct ShownPage {
    page: String,
    pictures: Pictures,
    /// How far down the pictures start, in pixels.
    top: usize,
    problems: Sides<Option<PageProblem>>,
}

impl From<RenderedPage> for ShownPage {
    fn from(rendered: RenderedPage) -> Self {
        Self {
            page: rendered.page,
            pictures: rendered.rendered.into(),
            top: rendered.top,
            problems: rendered.problems,
        }
    }
}

impl ShownPages {
    pub(super) fn new(source: &Source, cx: &mut Context<LoadedReview>) -> Self {
        if !cx.has_global::<SharedWebApps>() {
            let apps = WebApps::new(source.data_folder.to_path_buf());
            let shared = Rc::new(BackgroundStore::new(apps, cx));
            cx.set_global(SharedWebApps(shared));
        }
        Self {
            app: None,
            running: cx.global::<SharedWebApps>().0.clone(),
            used_by: UsedBy(cx.entity_id().as_u64()),
            busy_with: None,
            shown: Shown::Nothing,
            used: None,
        }
    }

    pub(super) fn forget(&mut self, cx: &mut App) {
        if let Shown::Pages(pages, _) = std::mem::replace(&mut self.shown, Shown::Nothing) {
            pages.into_iter().for_each(|page| page.pictures.forget(cx));
        }
    }

    /// The servers would go on after the review.
    pub(super) fn stop(&self) -> impl Future<Output = ()> + use<> {
        let used_by = self.used_by;
        self.running.run(move |apps| apps.stop(used_by))
    }
}

/// One line when it was the same before.
fn tell_problems(problems: &Sides<Option<PageProblem>>) -> Vec<String> {
    let tell = |problem: &PageProblem| match problem {
        PageProblem::WentTo(address) => t!("pages.went_to", address = address).to_string(),
        PageProblem::Status(status) => t!("pages.status", status = status).to_string(),
        PageProblem::Error(error) => t!("pages.error", error = error).to_string(),
    };
    let before = problems.before.as_ref().map(tell);
    let now = problems.now.as_ref().map(tell);
    if let Some(problem) = before.as_ref().filter(|_| before == now) {
        return vec![t!("pages.problem_in_both", problem = problem).to_string()];
    }
    let before = before.map(|problem| t!("pages.problem_before", problem = problem).to_string());
    let now = now.map(|problem| t!("pages.problem_now", problem = problem).to_string());
    before.into_iter().chain(now).collect()
}

impl LoadedReview {
    pub(super) fn find_pages(live: &LiveChanges, cx: &mut Context<Self>) {
        let (root, settings) = (
            live.source.root.clone(),
            live.settings.rendering.web.clone(),
        );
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

    pub(super) fn has_page_code(&self, path: &str) -> bool {
        let settings = &self.live.settings.rendering.web;
        let app = self.pages.app.as_ref();
        app.is_some_and(|app| app.has_page_code(path, settings))
    }

    /// Null when there is no app to look at.
    pub(super) fn show_pages(&self, cx: &Context<Self>) -> Option<Div> {
        let app = self.pages.app.as_ref()?;
        let quiet = cx.theme().muted_foreground;
        let work = |id: &'static str, text: String, work: PageWork| {
            Button::new(id)
                .link()
                .xsmall()
                .label(text)
                .on_click(cx.listener(move |review, _, _, cx| review.work_on_pages(work, cx)))
        };
        let make = |text: String| work("make pages", text, PageWork::Pictures);
        let has_tried = matches!(self.pages.shown, Shown::Pages(..) | Shown::Problem(_));
        let sign_in = (has_tried && self.pages.busy_with.is_none())
            .then(|| work("sign in", t!("pages.sign_in").to_string(), PageWork::SignIn));
        let section = show_section_with(t!("pages.title").to_string(), sign_in, cx);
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
                Shown::Pages(_, made_for) if made_for.iter().ne(self.patches()) => {
                    links.child(make(t!("pages.changed").to_string()))
                }
                Shown::Pages(..) | Shown::Problem(_) => {
                    links.child(make(t!("rendering.again").to_string()))
                }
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
                show_choices(&self.programs, "pages", text.to_string(), *trust, no)
            }
            Shown::Problem(reason) => div()
                .text_color(cx.theme().danger)
                .whitespace_normal()
                .child(reason.clone()),
            Shown::Pages(pages, _) => {
                let pages = pages.iter();
                let pages = pages.map(|page| self.show_pictures_of(page, cx));
                div().flex().flex_col().gap_3().children(pages)
            }
        };
        Some(section.child(div().flex().flex_col().gap_2().child(shown).child(links)))
    }

    /// One line when nothing changed, except when the pictures may show something else than the page. A click on the pictures opens the page too.
    fn show_pictures_of(&self, shown: &ShownPage, cx: &Context<Self>) -> Div {
        let ShownPage {
            page,
            pictures,
            top,
            problems,
        } = shown;
        let problems = tell_problems(problems);
        let is_as_before = pictures.looks_the_same && problems.is_empty();
        let use_it = |page: String| {
            cx.listener(move |review, _: &ClickEvent, window, cx| {
                review.use_page(page.clone(), window, cx);
            })
        };
        let open = Button::new(SharedString::from(format!("use page {page}")))
            .link()
            .xsmall()
            .label(t!("pages.use").to_string())
            .on_click(use_it(page.to_owned()));
        let about = if is_as_before {
            Some(t!("rendering.same"))
        } else {
            (*top > 0).then(|| t!("pages.further_down", pixels = top))
        };
        let about = about.map(|about| {
            let quiet = div().text_color(cx.theme().muted_foreground);
            quiet.child(about.to_string())
        });
        let shown = (!is_as_before).then(|| {
            let web = &self.live.settings.rendering.web;
            let height = web.shown_height as f32;
            // Two pages beside each other.
            let widest = 2. * height * web.width as f32 / web.height as f32;
            div()
                .id(SharedString::from(format!("pictures of page {page}")))
                .cursor_pointer()
                .max_w(px(widest))
                .on_click(use_it(page.to_owned()))
                .child(pictures.show(px(height), cx))
        });
        let name = div().flex().items_center().gap_3();
        let name = name.child(page.to_owned()).children(about).child(open);
        let all = div().flex().flex_col().gap_1();
        let warning = cx.theme().warning;
        let problems = problems.into_iter();
        let problems = problems.map(|text| div().text_color(warning).child(text));
        all.child(name).children(problems).children(shown)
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
        let programs = self.programs.read(cx);
        let (settings, allowed) = (programs.settings.web.clone(), programs.allowed);
        let limits = programs.settings.limits();
        let source = self.live.source.clone();
        let made_for = self.patches().cloned().collect();
        let used_by = self.pages.used_by;
        let working = self.pages.running.run(move |apps| {
            let review = AppInReview {
                code: source.compared(),
                app: &app,
                used_by,
                settings: &settings,
                limits,
                allowed,
            };
            if work == PageWork::SignIn
                && let Some(trust) = apps.sign_in(review)?
            {
                return Ok(PagesAnswer::NeedsTrust(trust));
            }
            apps.render(review)
        });
        cx.spawn(async move |review, cx| {
            let answer: Result<PagesAnswer, RunningError> = working.await;
            let _ = review.update(cx, |review, cx| {
                review.pages.forget(cx);
                review.pages.busy_with = None;
                review.pages.shown = match answer {
                    Ok(PagesAnswer::Rendered(pages)) => {
                        let pages = pages.into_iter().map(ShownPage::from);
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
