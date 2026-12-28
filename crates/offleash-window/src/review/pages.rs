//! The pages of a web app, before and now. The user looks at pictures of them, or uses the pages themselves.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::mem::replace;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    App, ClickEvent, Context, Div, Entity, Global, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use offleash_core::changes::Changes;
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
use crate::other_programs::{OtherPrograms, show_choices};
use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;
use crate::review::using_pages::UsedPages;
use crate::sections::show_section_with;
use crate::side_by_side::Pictures;

/// All reviews share them, because two of them can't use the same copy at the same time.
struct SharedWebApps(Rc<BackgroundStore<WebApps>>);

impl Global for SharedWebApps {}

impl SharedWebApps {
    fn find(data_folder: &Path, cx: &mut App) -> Rc<BackgroundStore<WebApps>> {
        if !cx.has_global::<Self>() {
            let apps = WebApps::new(data_folder.to_path_buf());
            let shared = Rc::new(BackgroundStore::new(apps, cx));
            cx.set_global(Self(shared));
        }
        cx.global::<Self>().0.clone()
    }
}

pub(super) struct ShownPages {
    pub(super) source: Source,
    pub(super) programs: Entity<OtherPrograms>,
    /// Null when the user set up no app for this repository, or until that is known.
    pub(super) app: Option<WebApp>,
    pub(super) running: Rc<BackgroundStore<WebApps>>,
    /// How the apps know these pages.
    pub(super) used_by: UsedBy,
    /// Is another one when the code is.
    code: u64,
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

impl ShownPages {
    pub(super) fn new(
        source: Source,
        changes: &Changes,
        programs: Entity<OtherPrograms>,
        cx: &mut Context<LoadedReview>,
    ) -> Self {
        let running = SharedWebApps::find(&source.data_folder, cx);
        Self {
            source,
            programs,
            app: None,
            running,
            used_by: UsedBy(cx.entity_id().as_u64()),
            code: mark_of(changes),
            busy_with: None,
            shown: Shown::Nothing,
            used: None,
        }
    }

    /// The servers would go on after the review.
    pub(super) fn stop(&self) -> impl Future<Output = ()> + use<> {
        let used_by = self.used_by;
        self.running.run(move |apps| apps.stop(used_by))
    }

    /// Without one there is nothing to show.
    pub fn has_app(&self) -> bool {
        self.app.is_some()
    }

    /// They need all the room then.
    pub fn is_used(&self) -> bool {
        self.used.is_some()
    }

    /// Whether the file changes how a page looks.
    pub fn has_code(&self, path: &str, cx: &App) -> bool {
        let settings = &self.programs.read(cx).settings.web;
        let app = self.app.as_ref();
        app.is_some_and(|app| app.has_page_code(path, settings))
    }

    /// Pictures of earlier code are then marked as old.
    pub fn follow_code(&mut self, changes: &Changes) {
        self.code = mark_of(changes);
    }

    /// Back to the pictures.
    pub fn stop_using(&mut self) {
        self.used = None;
    }
}

fn mark_of(changes: &Changes) -> u64 {
    let mut mark = DefaultHasher::new();
    for change in changes.files() {
        change.patch.hash(&mut mark);
    }
    mark.finish()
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

impl ShownPages {
    pub(super) fn forget_pictures(&mut self, cx: &mut App) {
        if let Shown::Pages(pages, _) = replace(&mut self.shown, Shown::Nothing) {
            pages.into_iter().for_each(|page| page.pictures.forget(cx));
        }
    }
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

    /// Empty when there is no app to look at.
    pub(super) fn show_pictures(&self, cx: &Context<Self>) -> Div {
        let Some(app) = &self.pages.app else {
            return div();
        };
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
                Shown::Pages(_, code) if *code != self.pages.code => {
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
        section.child(div().flex().flex_col().gap_2().child(shown).child(links))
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
        let source = self.pages.source.clone();
        let code = self.pages.code;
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
                review.pages.forget_pictures(cx);
                review.pages.busy_with = None;
                review.pages.shown = match answer {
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
