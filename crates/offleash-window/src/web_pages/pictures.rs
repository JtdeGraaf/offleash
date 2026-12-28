//! Pictures of the pages, before and now, and the way to use a page.

use std::mem::replace;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    App, ClickEvent, Context, Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use offleash_core::running::RunningError;
use offleash_core::trust::Trust;
use offleash_core::web_apps::{PageProblem, PagesAnswer, RenderedPage, Sides};
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::other_programs::show_choices;
use crate::sections::show_section_with;
use crate::side_by_side::Pictures;
use crate::web_pages::WebPages;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PageWork {
    Pictures,
    SignIn,
}

pub(super) enum Shown {
    Nothing,
    /// With the code that these were made of.
    Pages(Vec<PageInPictures>, u64),
    Question(Trust),
    Problem(SharedString),
}

pub(super) struct PageInPictures {
    page: String,
    pictures: Pictures,
    /// How far down the pictures start, in pixels.
    top: usize,
    problems: Sides<Option<PageProblem>>,
}

impl From<RenderedPage> for PageInPictures {
    fn from(rendered: RenderedPage) -> Self {
        Self {
            page: rendered.page,
            pictures: rendered.rendered.into(),
            top: rendered.top,
            problems: rendered.problems,
        }
    }
}

/// One line when it was the same before.
fn tell_problems(problems: &Sides<Option<PageProblem>>) -> Vec<String> {
    let tell = |problem: &PageProblem| match problem {
        PageProblem::WentTo(address) => t!("pages.went_to", address = address).to_string(),
        PageProblem::Status(status) => t!("pages.status", status = status).to_string(),
        PageProblem::Error(error) => t!("pages.error", error = error).to_string(),
        PageProblem::NeverReady(seconds) => t!("pages.never_ready", seconds = seconds).to_string(),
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

impl WebPages {
    pub(super) fn forget_pictures(&mut self, cx: &mut App) {
        if let Shown::Pages(pages, _) = replace(&mut self.shown, Shown::Nothing) {
            pages.into_iter().for_each(|page| page.pictures.forget(cx));
        }
    }

    /// Empty when there is no app to look at.
    pub(super) fn show_pictures(&self, cx: &Context<Self>) -> Div {
        let Some(app) = &self.app else {
            return div();
        };
        let quiet = cx.theme().muted_foreground;
        let work = |id: &'static str, text: String, work: PageWork| {
            Button::new(id)
                .link()
                .xsmall()
                .label(text)
                .on_click(cx.listener(move |pages, _, _, cx| pages.work_on_pages(work, cx)))
        };
        let make = |text: String| work("make pages", text, PageWork::Pictures);
        let has_tried = matches!(self.shown, Shown::Pages(..) | Shown::Problem(_));
        let sign_in = (has_tried && self.busy_with.is_none())
            .then(|| work("sign in", t!("pages.sign_in").to_string(), PageWork::SignIn));
        let section = show_section_with(t!("pages.title").to_string(), sign_in, cx);
        let links = div().flex().gap_4();
        let links = match self.busy_with {
            Some(PageWork::Pictures) => links.text_color(quiet).child(t!("pages.busy").to_string()),
            Some(PageWork::SignIn) => links
                .text_color(quiet)
                .child(t!("pages.signing_in").to_string()),
            None => match &self.shown {
                Shown::Nothing => {
                    let text = t!("pages.show", pages = app.pages.join(", "));
                    links.child(make(text.to_string()))
                }
                Shown::Question(_) => links,
                Shown::Pages(_, code) if *code != self.code => {
                    links.child(make(t!("pages.changed").to_string()))
                }
                Shown::Pages(..) | Shown::Problem(_) => {
                    links.child(make(t!("rendering.again").to_string()))
                }
            },
        };
        let first_browser = self.busy_with.is_none();
        let first_browser = first_browser.then(|| self.show_way_to_first_browser(cx));
        let links = links.children(first_browser.flatten());
        let shown = match &self.shown {
            Shown::Nothing => div(),
            Shown::Question(trust) => {
                let commands = [&app.install, &app.start].map(|command| command.join(" "));
                let commands = commands.into_iter().filter(|command| !command.is_empty());
                let commands = commands.collect::<Vec<_>>().join(" · ");
                let text = match trust {
                    Trust::WorkOfOthers => t!("pages.work_of_others", commands = commands),
                    Trust::NotGiven | Trust::Given => t!("pages.not_trusted", commands = commands),
                };
                let no = cx.listener(|pages, _, _, cx| {
                    pages.shown = Shown::Nothing;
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
        let shown = div().flex().flex_col().gap_2().child(shown);
        section.child(shown.children(self.tell_other_browser(cx)).child(links))
    }

    /// One line when nothing changed, except when the pictures may show something else than the page. A click on the pictures opens the page too.
    fn show_pictures_of(&self, shown: &PageInPictures, cx: &Context<Self>) -> Div {
        let PageInPictures {
            page,
            pictures,
            top,
            problems,
        } = shown;
        let problems = tell_problems(problems);
        let is_as_before = pictures.looks_the_same && problems.is_empty();
        let use_it = |page: String| {
            cx.listener(move |pages, _: &ClickEvent, window, cx| {
                pages.use_page(page.clone(), window, cx);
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
        let has_pictures = !is_as_before && !pictures.sides().is_empty();
        let shown = has_pictures.then(|| {
            let web = &self.programs.read(cx).settings.web;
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

    pub(super) fn go_on_after_yes(&mut self, cx: &mut Context<Self>) {
        // Only when the pages asked for that yes.
        if matches!(self.shown, Shown::Question(_)) {
            self.shown = Shown::Nothing;
            self.work_on_pages(PageWork::Pictures, cx);
        }
    }

    pub(super) fn work_on_pages(&mut self, work: PageWork, cx: &mut Context<Self>) {
        let Some(asked) = self.ask_app(cx) else {
            return;
        };
        self.busy_with = Some(work);
        let code = self.code;
        let working = self.running.run(move |apps| {
            let asked = asked.read_settings_again();
            let mut work_on = || {
                if work == PageWork::SignIn
                    && let Some(trust) = apps.sign_in(asked.review())?
                {
                    return Ok(PagesAnswer::NeedsTrust(trust));
                }
                apps.render(asked.review())
            };
            let answer: Result<PagesAnswer, RunningError> = work_on();
            (answer, asked, apps.browser_used_instead())
        });
        cx.spawn(async move |pages, cx| {
            let (answer, asked, other_browser) = working.await;
            let _ = pages.update(cx, |pages, cx| {
                pages.forget_pictures(cx);
                pages.busy_with = None;
                pages.remember_app(asked, other_browser, cx);
                pages.shown = match answer {
                    Ok(PagesAnswer::Rendered(pages)) => {
                        let pages = pages.into_iter().map(PageInPictures::from);
                        Shown::Pages(pages.collect(), code)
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
}
