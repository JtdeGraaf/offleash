//! The pages of an app: how to start it, pictures of the pages before and now, and the way to use a page.

use std::mem::replace;

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::{
    App, AppContext as _, Context, Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px, rems,
};
use offleash_core::comments::Side;
use offleash_core::running::RunningError;
use offleash_core::running::progress::{Sides, Step};
use offleash_core::settings::WebApp;
use offleash_core::trust::Trust;
use offleash_core::web_apps::deployed::DeployedCommit;
use offleash_core::web_apps::setup::write_command;
use offleash_core::web_apps::{PageProblem, PagesAnswer, RenderedPage};
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::following::Following;
use crate::other_programs::show_choices;
use crate::side_by_side::Pictures;
use crate::web_pages::WebPages;
use crate::web_pages::asked_app::{AskedApp, follow_app};
use crate::web_pages::deployed::whole_title_of;

/// Longer lines are hard to follow.
const WIDEST_REMS: f32 = 75.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PageWork {
    Pictures,
    /// In this version.
    SignIn(Side),
}

pub(super) enum Shown {
    Nothing,
    Pages {
        pages: Vec<PageInPictures>,
        /// Of which these were made.
        code: u64,
        /// What the versions run that are deployed.
        commits: Sides<Option<DeployedCommit>>,
    },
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

impl PageInPictures {
    fn new(rendered: RenderedPage, app: &WebApp) -> Self {
        let titles = Sides {
            before: whole_title_of(app, Side::Old),
            now: whole_title_of(app, Side::New),
        };
        Self {
            page: rendered.page,
            pictures: Pictures::from(rendered.rendered).with_titles(titles),
            top: rendered.top,
            problems: rendered.problems,
        }
    }
}

pub(super) fn tell_problem(problem: &PageProblem) -> String {
    match problem {
        PageProblem::WentTo(address) => t!("pages.went_to", address = address),
        PageProblem::AsksToSignIn => t!("pages.asks_to_sign_in"),
        PageProblem::Status(status) => t!("pages.status", status = status),
        PageProblem::Error(error) => t!("pages.error", error = error),
        PageProblem::NoAnswer(reason) => t!("pages.no_answer", reason = reason),
        PageProblem::NeverReady(seconds) => t!("pages.never_ready", seconds = seconds),
    }
    .to_string()
}

/// Everything that runs after a yes.
pub(super) fn commands_of(app: &WebApp) -> String {
    let commands = [&app.install, &app.build, &app.start];
    let commands = commands.map(|command| write_command(command));
    let commands = commands.into_iter().filter(|command| !command.is_empty());
    commands.collect::<Vec<_>>().join(" · ")
}

/// What the user says yes to in a review.
pub(super) fn tell_question(app: &WebApp, trust: Trust) -> String {
    let commands = commands_of(app);
    let versions = match (app.deployed_at(Side::Old), app.deployed_at(Side::New)) {
        (Some(_), _) => t!("pages.for_now"),
        (None, Some(_)) => t!("pages.for_before"),
        (None, None) => t!("pages.for_both"),
    };
    match trust {
        Trust::WorkOfOthers => {
            t!(
                "pages.work_of_others",
                versions = versions,
                commands = commands
            )
        }
        Trust::NotGiven | Trust::Given => {
            t!(
                "pages.not_trusted",
                versions = versions,
                commands = commands
            )
        }
    }
    .to_string()
}

/// One line when it was the same before.
fn tell_problems(problems: &Sides<Option<PageProblem>>) -> Vec<String> {
    let before = problems.before.as_ref().map(tell_problem);
    let now = problems.now.as_ref().map(tell_problem);
    if let Some(problem) = before.as_ref().filter(|_| before == now) {
        return vec![t!("pages.problem_in_both", problem = problem).to_string()];
    }
    let before = before.map(|problem| t!("pages.problem_before", problem = problem).to_string());
    let now = now.map(|problem| t!("pages.problem_now", problem = problem).to_string());
    before.into_iter().chain(now).collect()
}

impl WebPages {
    pub(super) fn forget_pictures(&mut self, cx: &mut App) {
        if let Shown::Pages { pages, .. } = replace(&mut self.shown, Shown::Nothing) {
            pages.into_iter().for_each(|page| page.pictures.forget(cx));
        }
    }

    /// The app, its pages, and how they looked before and look now. Without an app, the way to set it up.
    pub(super) fn show_page_list(&self, cx: &Context<Self>) -> Div {
        let page = div().flex().flex_col().gap_4().w_full();
        if let Some(list) = &self.setting_up {
            return page.child(list.clone());
        }
        let Some(app) = &self.chosen_app() else {
            return page;
        };
        let page = page
            .max_w(rems(WIDEST_REMS))
            .p_4()
            .child(self.show_app_bar(app, cx));
        if self.busy_with.is_some() {
            return page.children(self.show_waiting(cx));
        }
        page.children(self.show_deployed(app, cx))
            .children(self.show_sign_in(app, cx))
            .child(self.show_answer(app, cx))
            .children(self.following.clone())
            .children(self.tell_other_browser(cx))
            .children(self.show_way_to_first_browser(cx))
    }

    /// Which app it is, with what the user can do with it.
    fn show_app_bar(&self, app: &WebApp, cx: &Context<Self>) -> Div {
        let apps = self.apps.iter().flatten();
        let folders: Vec<String> = apps.map(|app| app.folder.clone()).collect();
        let choice = (folders.len() > 1).then(|| {
            let buttons = folders.iter().map(|folder| {
                let button = Button::new(SharedString::from(format!("app in {folder}")));
                let button = button.label(folder.clone());
                button.selected(*folder == app.folder)
            });
            let choice = ButtonGroup::new("apps of repository").outline().small();
            choice
                .children(buttons)
                .disabled(self.busy_with.is_some())
                .on_click(cx.listener(|pages, clicked: &Vec<usize>, _, cx| {
                    if let Some(place) = clicked.first() {
                        pages.choose_app(*place, cx);
                    }
                }))
        });
        let text = match &self.shown {
            // One that is deployed doesn't change with it.
            Shown::Pages { code, .. }
                if *code != self.code && app.deployed_at(Side::New).is_none() =>
            {
                t!("pages.changed")
            }
            Shown::Pages { .. } | Shown::Problem(_) => t!("pages.again"),
            Shown::Nothing | Shown::Question(_) => t!("pages.show"),
        };
        let is_first = matches!(self.shown, Shown::Nothing);
        let make = Button::new("make pages").small().label(text.to_string());
        let make = if is_first {
            make.primary()
        } else {
            make.outline()
        };
        let make = make.on_click(cx.listener(|pages, _, _, cx| {
            pages.work_on_pages(PageWork::Pictures, cx);
        }));
        let may_make = self.busy_with.is_none() && !matches!(self.shown, Shown::Question(_));
        let change = Button::new("change setup")
            .ghost()
            .small()
            .label(t!("pages.change_setup").to_string())
            .on_click(cx.listener(|pages, _, _, cx| {
                if let Some(app) = &pages.app {
                    pages.set_up(app.repository.clone(), cx);
                }
            }));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(div().text_base().child(t!("pages.title").to_string()))
            .children(choice)
            .children(may_make.then_some(make))
            .child(change)
    }

    fn choose_app(&mut self, place: usize, cx: &mut Context<Self>) {
        self.app = self.apps.iter().flatten().nth(place).cloned();
        self.runs_code = Sides::default();
        self.forget_pictures(cx);
        self.following = None;
        cx.notify();
    }

    fn show_waiting(&self, cx: &Context<Self>) -> Option<Div> {
        let text = match self.busy_with? {
            PageWork::Pictures if self.chosen_app()?.runs_code() => t!("pages.busy"),
            PageWork::Pictures => t!("pages.busy_with_pictures"),
            PageWork::SignIn(_) => t!("pages.signing_in"),
        };
        let text = div().whitespace_normal().child(text.to_string());
        let text = text.text_color(cx.theme().muted_foreground);
        let all = div().flex().flex_col().gap_2().child(text);
        Some(all.children(self.following.clone()))
    }

    /// Null when no page asks for it.
    fn show_sign_in(&self, app: &WebApp, cx: &Context<Self>) -> Option<Div> {
        let Shown::Pages { pages, .. } = &self.shown else {
            return None;
        };
        let asks = |side: Side| {
            let mut problems = pages.iter().filter_map(|page| match side {
                Side::Old => page.problems.before.as_ref(),
                Side::New => page.problems.now.as_ref(),
            });
            problems.find(|problem| problem.may_need_sign_in())
        };
        let mut asking: Vec<_> = [Side::New, Side::Old]
            .into_iter()
            .filter_map(|side| Some((app.address_of(side, ""), side, asks(side)?)))
            .collect();
        // Who is signed in at an address is that for both versions.
        asking.dedup_by(|one, other| one.0 == other.0);
        let (_, _, first) = asking.first()?;
        let text = t!("pages.may_need_sign_in", problem = tell_problem(first));
        let ways = asking.iter().map(|(address, side, _)| {
            let text = if app.has_deployed() {
                t!("pages.sign_in_at", address = address.trim_end_matches('/'))
            } else {
                t!("pages.sign_in")
            };
            let side = *side;
            let sign_in = Button::new(SharedString::from(format!("sign in {side:?}")));
            let sign_in = sign_in.primary().small().label(text.to_string());
            sign_in.on_click(cx.listener(move |pages, _, _, cx| {
                pages.work_on_pages(PageWork::SignIn(side), cx);
            }))
        });
        let ways = div().flex().flex_wrap().gap_2().children(ways);
        let step = div().flex().flex_col().gap_2().p_3();
        let step = step.border_1().border_color(cx.theme().border);
        let step = step.rounded(cx.theme().radius);
        let step = step.child(div().whitespace_normal().child(text.to_string()));
        Some(step.child(ways))
    }

    fn show_answer(&self, app: &WebApp, cx: &Context<Self>) -> Div {
        match &self.shown {
            // They can be opened without pictures too.
            Shown::Nothing => {
                let pages = app.pages.iter().map(|page| {
                    let row = div().flex().items_center().gap_3();
                    row.child(page.clone()).child(Self::show_way_to(page, cx))
                });
                div().flex().flex_col().gap_1().children(pages)
            }
            Shown::Question(trust) => {
                let text = tell_question(app, *trust);
                let no = cx.listener(|pages, _, _, cx| {
                    pages.shown = Shown::Nothing;
                    pages.wanted_after_yes = None;
                    cx.notify();
                });
                show_choices(&self.programs, "pages", text, *trust, no)
            }
            Shown::Problem(reason) => div()
                .text_color(cx.theme().danger)
                .whitespace_normal()
                .child(reason.clone()),
            Shown::Pages { pages, .. } => {
                let pages = pages.iter();
                let pages = pages.map(|page| self.show_pictures_of(page, cx));
                div().flex().flex_col().gap_3().children(pages)
            }
        }
    }

    fn show_way_to(page: &str, cx: &Context<Self>) -> Button {
        let wanted = page.to_owned();
        Button::new(SharedString::from(format!("use page {page}")))
            .link()
            .xsmall()
            .label(t!("pages.use").to_string())
            .on_click(cx.listener(move |pages, _, window, cx| {
                pages.use_page(wanted.clone(), window, cx);
            }))
    }

    pub(super) fn follow(&mut self, asked: &AskedApp, last: &[Step], cx: &mut Context<Self>) {
        let most_lines = asked.settings.web.shown_log_lines;
        self.following = Some(cx.new(|cx| {
            let working = asked.working.clone();
            follow_app(working, &asked.app, last, most_lines, cx)
        }));
    }

    /// The step that failed stays on screen.
    pub(super) fn stop_following(&mut self, has_failed: bool, cx: &mut Context<Self>) {
        if !has_failed {
            self.following = None;
        }
        if let Some(following) = &self.following {
            following.update(cx, Following::finish);
        }
    }

    /// One line when nothing changed, except when the pictures may show something else than the page. A click on the
    /// pictures opens the page too.
    fn show_pictures_of(&self, shown: &PageInPictures, cx: &Context<Self>) -> Div {
        let PageInPictures {
            page,
            pictures,
            top,
            problems,
        } = shown;
        let problems = tell_problems(problems);
        let is_as_before = pictures.looks_the_same && problems.is_empty();
        let open = Self::show_way_to(page, cx);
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
            let wanted = page.clone();
            let web = &self.programs.read(cx).settings.web;
            let height = web.shown_height as f32;
            // Two pages beside each other.
            let widest = 2. * height * web.width as f32 / web.height as f32;
            div()
                .id(SharedString::from(format!("pictures of page {page}")))
                .cursor_pointer()
                .max_w(px(widest))
                .on_click(cx.listener(move |pages, _, window, cx| {
                    pages.use_page(wanted.clone(), window, cx);
                }))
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
            self.wants_page = self.wanted_after_yes.take();
            if self.wants_page.is_none() {
                self.work_on_pages(PageWork::Pictures, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn work_on_pages(&mut self, work: PageWork, cx: &mut Context<Self>) {
        let Some(asked) = self.ask_app(cx) else {
            return;
        };
        self.busy_with = Some(work);
        let last: &[Step] = match work {
            PageWork::Pictures => &[Step::TakingPictures],
            PageWork::SignIn(_) => &[Step::SigningIn, Step::TakingPictures],
        };
        self.follow(&asked, last, cx);
        let code = self.code;
        let working = self.running.run(move |apps| {
            let asked = asked.read_settings_again();
            let mut work_on = || {
                if let PageWork::SignIn(side) = work
                    && let Some(trust) = apps.sign_in(asked.review(), side)?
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
                let has_failed = answer
                    .as_ref()
                    .is_err_and(|error| !matches!(error, RunningError::Cancelled));
                pages.stop_following(has_failed, cx);
                let app = asked.app.clone();
                pages.remember_app(asked, other_browser, cx);
                pages.shown = match answer {
                    Ok(PagesAnswer::Rendered(pages, commits)) => {
                        let pages = pages.into_iter();
                        let pages = pages.map(|page| PageInPictures::new(page, &app));
                        Shown::Pages {
                            pages: pages.collect(),
                            code,
                            commits,
                        }
                    }
                    Ok(PagesAnswer::NeedsTrust(trust)) => Shown::Question(trust),
                    Err(RunningError::Cancelled) => Shown::Nothing,
                    Err(error) => Shown::Problem(error.text().into()),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
