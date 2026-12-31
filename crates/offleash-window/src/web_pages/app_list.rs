//! The web apps that the user set up, with the way to add, change and test one.

mod form;
mod proposals;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _};
use gpui_kit::{
    Anchor, App, AppContext as _, Context, Div, Entity, EventEmitter, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, relative, rems,
};
use offleash_core::comments::Side;
use offleash_core::page_requests::PageRequests;
use offleash_core::running::RunningError;
use offleash_core::running::progress::{Step, Working};
use offleash_core::settings::{RenderingSettings, Settings, SettingsError, SettingsFile, WebApp};
use offleash_core::trust::Trust;
use offleash_core::web_apps::setup::{Mistake, WrittenApp, write_command};
use offleash_core::web_apps::{
    FoundBrowser, PageProblem, TestAnswer, WebApps, find_browsers, find_same_app,
    only_of_repository,
};
use rust_i18n::t;

use crate::background::{BackgroundStore, run_in_background};
use crate::error_text::ErrorText as _;
use crate::following::Following;
use crate::menus::{menu_item, show_more};
use crate::other_programs::{OtherPrograms, OtherProgramsEvent, show_choices};
use crate::sections::WIDEST_REMS;
use crate::web_pages::SharedWebApps;
use crate::web_pages::app_list::form::{AppForm, tell_setup_problem};
use crate::web_pages::app_list::proposals::forget_proposal;
use crate::web_pages::asked_app::follow_app;
use crate::web_pages::pictures::{commands_of, tell_problem, tell_question};

/// Changes when the user saved a web app, so reviews that are open look again.
#[derive(Default)]
pub(super) struct SavedApps;

impl Global for SavedApps {}

/// Which apps the list is about.
pub enum ListedApps {
    All,
    /// Those of one repository, with the folder in which its code is looked at.
    Of {
        repository: PathBuf,
        root: PathBuf,
        /// What the user allowed for that code.
        programs: Entity<OtherPrograms>,
    },
}

impl ListedApps {
    /// Null for those of all repositories.
    fn root(&self) -> Option<PathBuf> {
        match self {
            Self::All => None,
            Self::Of { root, .. } => Some(root.clone()),
        }
    }
}

/// What is saved now.
struct ReadApps {
    settings: Settings,
    apps: Vec<WebApp>,
    browsers: Vec<FoundBrowser>,
    /// Of agents. The user decides about them.
    proposals: Vec<Proposed>,
}

struct Proposed {
    app: WebApp,
    /// The one it changes. Null for a new one.
    own: Option<WebApp>,
}

/// `root` is as in `ListedApps`.
fn read_apps(
    file: &SettingsFile,
    data_folder: &Path,
    root: Option<&Path>,
) -> Result<ReadApps, String> {
    let settings = file.read().map_err(|error| error.text())?;
    let only_listed = |apps: Vec<WebApp>| match root {
        Some(root) => only_of_repository(root, apps).map_err(|error| error.text()),
        None => Ok(apps),
    };
    let web = &settings.rendering.web;
    let apps = only_listed(web.apps.clone())?;
    // The apps can be changed just as well without them.
    let proposals = PageRequests::open(data_folder).and_then(|one| one.proposals());
    let proposals = only_listed(proposals.unwrap_or_default())?.into_iter();
    let proposals = proposals.map(|app| Proposed {
        own: find_same_app(&app, &apps).cloned(),
        app,
    });
    Ok(ReadApps {
        proposals: proposals.collect(),
        browsers: find_browsers(web),
        apps,
        settings,
    })
}

/// Why an app was not saved.
enum NotSaved {
    Mistakes(Vec<Mistake>),
    Problem(String),
}

/// What the user wants to save.
struct ToSave {
    /// Null for a new app.
    replaced: Option<AppPlace>,
    /// Null when no agent filled it in.
    proposal: Option<WebApp>,
    /// Otherwise what the user typed in the form is about something else.
    is_from_form: bool,
    after: AfterSaving,
}

/// The repository and the folder in it. There is one app for each.
type AppPlace = (PathBuf, String);

fn place_of(app: &WebApp) -> AppPlace {
    (app.repository.clone(), app.folder.clone())
}

/// Such as `shop/web`.
fn name_of(app: &WebApp) -> String {
    let name = app.repository.file_name().unwrap_or_default();
    let name = name.to_string_lossy();
    if app.folder.is_empty() {
        name.into_owned()
    } else {
        format!("{name}/{}", app.folder)
    }
}

enum Test {
    Busy(Working, Entity<Following>),
    /// The user has to say yes to running this code first.
    Question(Trust, Entity<OtherPrograms>),
    Works(Option<PageProblem>),
    Failed(SharedString, Entity<Following>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterSaving {
    Nothing,
    Test,
}

/// The user wants to go back to where they were.
pub struct Left;

impl EventEmitter<Left> for WebAppList {}

/// Also when the user stopped it.
pub(super) struct TestEnded;

impl EventEmitter<TestEnded> for WebAppList {}

pub struct WebAppList {
    listed: ListedApps,
    data_folder: PathBuf,
    settings: SettingsFile,
    running: Rc<BackgroundStore<WebApps>>,
    /// Null until they are read, or when there is a mistake in them.
    read: Option<ReadApps>,
    /// What the user allowed, by repository. Only for a list of all apps.
    programs: HashMap<PathBuf, Entity<OtherPrograms>>,
    /// The folder of the app to test for an agent, as soon as the settings are read.
    wants_test: Option<String>,
    last_tested: Option<AppPlace>,
    tests: HashMap<AppPlace, Test>,
    form: Option<AppForm>,
    /// Asks before it goes.
    removing: Option<AppPlace>,
    problem: Option<SharedString>,
}

impl WebAppList {
    pub fn new(data_folder: &Path, listed: ListedApps, cx: &mut Context<Self>) -> Self {
        cx.default_global::<SavedApps>();
        cx.observe_global::<SavedApps>(|list, cx| list.change_settings(|_| Ok(()), cx))
            .detach();
        if let ListedApps::Of { programs, .. } = &listed {
            cx.subscribe(programs, Self::go_on_after_yes).detach();
        }
        let list = Self {
            listed,
            data_folder: data_folder.to_owned(),
            settings: SettingsFile::in_folder(data_folder),
            running: SharedWebApps::find(data_folder, cx),
            read: None,
            programs: HashMap::new(),
            wants_test: None,
            last_tested: None,
            tests: HashMap::new(),
            form: None,
            removing: None,
            problem: None,
        };
        list.change_settings(|_| Ok(()), cx);
        cx.on_release(|list, _| list.stop_tests()).detach();
        cx.on_app_quit(|list, _| {
            list.stop_tests();
            async {}
        })
        .detach();
        list
    }

    fn stop_tests(&self) {
        for test in self.tests.values() {
            if let Test::Busy(working, _) = test {
                working.cancel();
            }
        }
    }

    /// It was about the app as it was before.
    fn forget_test(&mut self, place: &AppPlace) {
        if let Some(Test::Busy(working, _)) = self.tests.remove(place) {
            working.cancel();
        }
    }

    /// They were about another setup.
    fn forget_changed_tests(&mut self, now: &[WebApp]) {
        let changed = self.apps().filter(|app| !now.contains(app));
        let changed: Vec<AppPlace> = changed.map(place_of).collect();
        for place in &changed {
            self.forget_test(place);
        }
    }

    /// Reads them again after the change.
    fn change_settings(
        &self,
        change: impl FnOnce(&SettingsFile) -> Result<(), SettingsError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let (file, data_folder) = (self.settings.clone(), self.data_folder.clone());
        let root = self.listed.root();
        let changing = run_in_background(cx, move || {
            change(&file).map_err(|error| error.text())?;
            read_apps(&file, &data_folder, root.as_deref())
        });
        cx.spawn(async move |list, cx| {
            let changed = changing.await;
            // The list can be closed in the meantime.
            let _ = list.update(cx, |list, cx| {
                match changed {
                    Ok(read) => {
                        list.forget_changed_tests(&read.apps);
                        list.read = Some(read);
                        list.problem = None;
                        list.start_wanted_test(cx);
                    }
                    Err(problem) => list.problem = Some(problem.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn is_of_review(&self) -> bool {
        matches!(self.listed, ListedApps::Of { .. })
    }

    fn apps(&self) -> impl Iterator<Item = &WebApp> {
        self.read.iter().flat_map(|read| &read.apps)
    }

    fn browsers(&self) -> &[FoundBrowser] {
        self.read.as_ref().map_or(&[], |read| &read.browsers)
    }

    /// The user looks at something else. How the tests ended stays, and so does what they typed.
    pub fn leave(&mut self, cx: &App) {
        if !self.has_unsaved_text(cx) {
            self.form = None;
        }
        (self.removing, self.problem) = (None, None);
        self.tests
            .retain(|_, test| !matches!(test, Test::Question(..)));
        let is_busy = |test: &Test| matches!(test, Test::Busy(..));
        if !self.tests.values().any(is_busy) {
            // A yes only counts while the list is on screen.
            self.programs.clear();
        }
    }

    /// Whether the user typed something that isn't saved.
    fn has_unsaved_text(&self, cx: &App) -> bool {
        let form = self.form.as_ref();
        form.is_some_and(|form| form.has_changes(cx))
    }

    /// Another form would throw away what the user typed. True when it may.
    fn may_open_form(&mut self, cx: &mut Context<Self>) -> bool {
        let is_in_the_way = self.has_unsaved_text(cx);
        if is_in_the_way {
            self.problem = Some(t!("web_apps.unsaved").to_string().into());
            cx.notify();
        }
        !is_in_the_way
    }

    fn open_form(&mut self, app: Option<&WebApp>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_open_form(cx) {
            return;
        }
        let written = app.map_or_else(
            || WrittenApp {
                repository: match &self.listed {
                    ListedApps::All => String::new(),
                    ListedApps::Of { repository, .. } => repository.display().to_string(),
                },
                pages: "/".to_owned(),
                ..Default::default()
            },
            WrittenApp::from,
        );
        self.form = Some(AppForm::new(written, app, None, window, cx));
        cx.notify();
    }

    fn close_form(&mut self, cx: &mut Context<Self>) {
        let form = self.form.as_mut();
        if form.is_some_and(|form| form.try_to_cancel(cx)) {
            self.form = None;
            self.problem = None;
        }
        cx.notify();
    }

    fn save_form(&mut self, after: AfterSaving, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            let written = form.written(cx);
            let to_save = ToSave {
                replaced: form.replaced.clone(),
                proposal: form.proposal.clone(),
                is_from_form: true,
                after,
            };
            self.save(move || written.read(), to_save, cx);
        }
    }

    fn save(
        &self,
        read: impl FnOnce() -> Result<WebApp, Vec<Mistake>> + Send + 'static,
        to_save: ToSave,
        cx: &mut Context<Self>,
    ) {
        let ToSave {
            replaced,
            proposal,
            is_from_form,
            after,
        } = to_save;
        let root = self.listed.root();
        let place_before = replaced.clone();
        let (file, data_folder) = (self.settings.clone(), self.data_folder.clone());
        let saving = run_in_background(cx, move || {
            let app = read().map_err(NotSaved::Mistakes)?;
            let replaced = replaced.as_ref();
            let replaced = replaced.map(|(repository, folder)| (&**repository, &**folder));
            file.save_web_app(&app, replaced)
                .map_err(|error| NotSaved::Problem(error.text()))?;
            if let Some(proposal) = &proposal {
                forget_proposal(&data_folder, proposal);
            }
            let read = read_apps(&file, &data_folder, root.as_deref());
            Ok((app, read.map_err(NotSaved::Problem)?))
        });
        cx.spawn(async move |list, cx| {
            let saved: Result<_, NotSaved> = saving.await;
            let _ = list.update(cx, |list, cx| {
                match saved {
                    Ok((app, read)) => {
                        list.read = Some(read);
                        if is_from_form {
                            list.form = None;
                        }
                        list.forget_test(&place_of(&app));
                        if let Some(place) = &place_before {
                            list.forget_test(place);
                        }
                        cx.set_global(SavedApps);
                        match after {
                            // There is nothing more to do here for a review.
                            AfterSaving::Nothing if list.is_of_review() => cx.emit(Left),
                            AfterSaving::Nothing => {}
                            AfterSaving::Test => list.test(app, cx),
                        }
                    }
                    Err(reason) => list.tell_not_saved(reason, is_from_form),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn tell_not_saved(&mut self, reason: NotSaved, is_from_form: bool) {
        let form = self.form.as_mut().filter(|_| is_from_form);
        match (form, reason) {
            (Some(form), NotSaved::Mistakes(mistakes)) => form.tell_mistakes(mistakes),
            (Some(form), NotSaved::Problem(problem)) => form.tell(problem.into()),
            (None, NotSaved::Mistakes(mistakes)) => {
                let texts = mistakes.iter();
                let texts = texts.map(|mistake| tell_setup_problem(&mistake.problem));
                self.problem = Some(texts.collect::<Vec<_>>().join(". ").into());
            }
            (None, NotSaved::Problem(problem)) => self.problem = Some(problem.into()),
        }
    }

    fn remove(&mut self, (repository, folder): AppPlace, cx: &mut Context<Self>) {
        self.removing = None;
        let file = self.settings.clone();
        let removing = run_in_background(cx, move || file.remove_web_app(&repository, &folder));
        cx.spawn(async move |list, cx| {
            let removed = removing.await;
            let _ = list.update(cx, |list, cx| {
                match removed {
                    Ok(()) => cx.set_global(SavedApps),
                    Err(error) => list.problem = Some(error.text().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn test(&mut self, app: WebApp, cx: &mut Context<Self>) {
        let place = place_of(&app);
        let working = Working::default();
        let Some(read) = &self.read else {
            return;
        };
        let most_lines = read.settings.rendering.web.shown_log_lines;
        let rendering = read.settings.rendering.clone();
        let programs = self.programs_for(&app, rendering, cx);
        let allowed = programs.read(cx).allowed;
        let following = cx.new(|cx| {
            let last = [Step::TakingPictures];
            follow_app(working.clone(), &app, &last, most_lines, cx)
        });
        self.forget_test(&place);
        let busy = Test::Busy(working.clone(), following.clone());
        self.tests.insert(place.clone(), busy);
        self.last_tested = Some(place.clone());
        let root = self.listed.root();
        let root = root.unwrap_or_else(|| app.repository.clone());
        let file = self.settings.clone();
        let testing = self.running.run(move |apps| {
            let settings = file.read().map_err(|error| error.text())?;
            let rendering = &settings.rendering;
            let limits = rendering.limits();
            let tested = apps.test(&root, &app, &rendering.web, limits, allowed, &working);
            match tested {
                Ok(answer) => Ok(Some(answer)),
                Err(RunningError::Cancelled) => Ok(None),
                Err(error) => Err(error.text()),
            }
        });
        cx.spawn(async move |list, cx| {
            let tested: Result<Option<TestAnswer>, String> = testing.await;
            let _ = list.update(cx, |list, cx| {
                // Another test can have taken its place, or the setup changed.
                let is_current = matches!(
                    list.tests.get(&place),
                    Some(Test::Busy(_, current)) if *current == following
                );
                if !is_current {
                    return cx.emit(TestEnded);
                }
                match tested {
                    Ok(Some(TestAnswer::Works(problem))) => {
                        list.tests.insert(place, Test::Works(problem));
                    }
                    Ok(Some(TestAnswer::NeedsTrust(trust))) => {
                        let question = Test::Question(trust, programs);
                        list.tests.insert(place, question);
                    }
                    Ok(None) => {
                        list.tests.remove(&place);
                    }
                    Err(reason) => {
                        following.update(cx, Following::finish);
                        let failed = Test::Failed(reason.into(), following);
                        list.tests.insert(place, failed);
                    }
                }
                cx.emit(TestEnded);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Who asks the user whether the code of this app may run.
    fn programs_for(
        &mut self,
        app: &WebApp,
        rendering: RenderingSettings,
        cx: &mut Context<Self>,
    ) -> Entity<OtherPrograms> {
        if let ListedApps::Of { programs, .. } = &self.listed {
            return programs.clone();
        }
        if let Some(programs) = self.programs.get(&app.repository) {
            return programs.clone();
        }
        let root = app.repository.clone();
        let programs = cx.new(|cx| OtherPrograms::new(&self.data_folder, root, rendering, cx));
        cx.subscribe(&programs, Self::go_on_after_yes).detach();
        let key = app.repository.clone();
        self.programs.insert(key, programs.clone());
        programs
    }

    fn go_on_after_yes(
        &mut self,
        programs: Entity<OtherPrograms>,
        event: &OtherProgramsEvent,
        cx: &mut Context<Self>,
    ) {
        if let OtherProgramsEvent::NotRemembered(reason) = event {
            let text = t!("review.not_remembered", reason = reason).to_string();
            self.problem = Some(text.into());
            return cx.notify();
        }
        let waits = |app: &&WebApp| {
            let test = self.tests.get(&place_of(app));
            matches!(test, Some(Test::Question(_, asked)) if *asked == programs)
        };
        let waiting: Vec<WebApp> = self.apps().filter(waits).cloned().collect();
        for app in waiting {
            self.test(app, cx);
        }
    }

    fn show_question(
        &self,
        app: &WebApp,
        trust: Trust,
        programs: &Entity<OtherPrograms>,
        cx: &Context<Self>,
    ) -> Div {
        let place = place_of(app);
        let no = cx.listener(move |list, _, _, cx| {
            list.tests.remove(&place);
            cx.notify();
        });
        let id = format!("test {}", name_of(app));
        let text = match (&self.listed, trust) {
            (ListedApps::Of { .. }, _) => tell_question(app, trust),
            (ListedApps::All, Trust::WorkOfOthers) => {
                t!("web_apps.work_of_others", commands = commands_of(app)).to_string()
            }
            (ListedApps::All, Trust::NotGiven | Trust::Given) => {
                t!("web_apps.not_trusted", commands = commands_of(app)).to_string()
            }
        };
        show_choices(programs, &id, text, trust, no)
    }

    fn show_app(&self, number: usize, app: &WebApp, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let test = self.tests.get(&place_of(app));
        let (status, color) = match test {
            None => (t!("web_apps.not_tested"), theme.muted_foreground),
            Some(Test::Busy(..)) => (t!("web_apps.testing"), theme.muted_foreground),
            Some(Test::Question(..)) => (t!("web_apps.asks"), theme.warning),
            Some(Test::Works(None)) => (t!("web_apps.works"), theme.success),
            Some(Test::Works(Some(_))) => (t!("web_apps.works_with_problem"), theme.warning),
            Some(Test::Failed(..)) => (t!("web_apps.failed"), theme.danger),
        };
        let name = name_of(app);
        let mut browsers = self.browsers().iter();
        let browser = browsers.find(|one| one.written == app.browser);
        let browser = browser.map_or_else(
            || match app.browser.as_str() {
                "" => t!("web_apps.any_browser").to_string(),
                other => other.to_owned(),
            },
            |browser| browser.name.clone(),
        );
        let start = div().font_family(theme.mono_font_family.clone());
        let start = if app.can_run_code() {
            start.truncate().child(write_command(&app.start))
        } else {
            div().truncate().child(t!("web_apps.deployed").to_string())
        };
        let cells = [
            div().truncate().child(name),
            start,
            div().truncate().child(app.address_of(Side::New, "")),
            div().truncate().child(app.pages.join(", ")),
            div().truncate().child(browser),
            div().text_color(color).child(status.to_string()),
        ];
        let row = show_columns(cells, self.show_work(number, app, cx));
        let below = match test {
            Some(Test::Busy(_, following)) => Some(div().child(following.clone())),
            Some(Test::Question(trust, programs)) => {
                Some(self.show_question(app, *trust, programs, cx))
            }
            Some(Test::Failed(reason, following)) => {
                let reason = div().text_color(theme.danger).child(reason.clone());
                let reason = reason.whitespace_normal();
                let all = div().flex().flex_col().gap_2();
                Some(all.child(following.clone()).child(reason))
            }
            Some(Test::Works(Some(problem))) => {
                let text = tell_problem(problem);
                Some(div().text_color(theme.warning).child(text))
            }
            Some(Test::Works(None)) if self.is_of_review() => {
                let text = t!("overview.see_pages").to_string();
                let see = show_way_back("see pages after test", text, cx);
                Some(div().flex().child(see.primary()))
            }
            Some(Test::Works(None)) | None => None,
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .child(row)
            .children(below.map(|below| below.pl_4().pb_2()))
    }

    fn show_work(&self, number: usize, app: &WebApp, cx: &Context<Self>) -> Div {
        let place = place_of(app);
        let is_busy = matches!(self.tests.get(&place), Some(Test::Busy(..)));
        let (tested, edited) = (app.clone(), app.clone());
        let test = Button::new(("test app", number))
            .outline()
            .xsmall()
            .label(t!("web_apps.test").to_string())
            .tooltip(t!("web_apps.test_hint").to_string())
            .disabled(is_busy)
            .on_click(cx.listener(move |list, _, _, cx| list.test(tested.clone(), cx)));
        let list = cx.entity();
        // The question whether it can go takes the place of the menu.
        let rest = if self.removing.as_ref() == Some(&place) {
            Button::new(("remove app", number))
                .danger()
                .xsmall()
                .label(t!("web_apps.surely_remove").to_string())
                .on_click(cx.listener(move |list, _, _, cx| list.remove(place.clone(), cx)))
                .into_any_element()
        } else {
            show_more(("more for app", number))
                .xsmall()
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let (edited, place) = (edited.clone(), place.clone());
                    let edit = menu_item(t!("web_apps.edit"), &list, move |list, window, cx| {
                        list.open_form(Some(&edited), window, cx);
                    });
                    let remove = menu_item(t!("web_apps.remove"), &list, move |list, _, cx| {
                        list.removing = Some(place.clone());
                        cx.notify();
                    });
                    menu.item(edit).item(remove)
                })
                .into_any_element()
        };
        div().flex().gap_1().child(test).child(rest)
    }
}

fn show_way_back(id: &'static str, text: String, cx: &Context<WebAppList>) -> Button {
    Button::new(id)
        .small()
        .label(text)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(Left)))
}

/// How wide each column is, next to the buttons.
const COLUMNS: [f32; 6] = [0.2, 0.26, 0.18, 0.12, 0.1, 0.14];

fn show_columns(cells: [Div; 6], work: Div) -> Div {
    let cells = cells.into_iter().zip(COLUMNS);
    let cells = cells.map(|(cell, width)| div().w(relative(width)).min_w_0().pr_3().child(cell));
    let cells = div().flex().flex_1().min_w_0().children(cells);
    let work = div().flex().flex_none().w_48().justify_end().child(work);
    div().flex().items_center().child(cells).child(work)
}

fn show_heading(cx: &App) -> Div {
    let names = [
        t!("web_apps.app"),
        t!("web_apps.starts_with"),
        t!("web_apps.address"),
        t!("web_apps.pages"),
        t!("web_apps.browser"),
        t!("web_apps.status"),
    ];
    show_columns(names.map(|name| div().child(name.to_string())), div())
        .text_color(cx.theme().muted_foreground)
        .pb_1()
        .border_b_1()
        .border_color(cx.theme().border)
}

impl Render for WebAppList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_apps = self.apps().next().is_some();
        let is_of_review = self.is_of_review();
        // There is nothing else to do here then.
        if is_of_review && self.read.is_some() && !has_apps && self.form.is_none() {
            self.open_form(None, window, cx);
        }
        // Without an app there are no pages to go back to.
        let back = (has_apps || !is_of_review).then(|| {
            let text = if is_of_review {
                t!("pages.title")
            } else {
                t!("web_apps.back")
            };
            let back = show_way_back("leave web apps", text.to_string(), cx).ghost();
            back.icon(IconName::ChevronLeft)
        });
        let title = if is_of_review && !has_apps {
            t!("web_apps.set_up")
        } else {
            t!("web_apps.title")
        };
        let problem = self.problem.clone();
        let problem = problem.map(|text| div().text_color(cx.theme().danger).child(text));
        let nothing = (self.read.is_some() && !has_apps && self.form.is_none()).then(|| {
            let text = div().text_color(cx.theme().muted_foreground);
            text.child(t!("web_apps.nothing").to_string())
        });
        let rows = self.apps().enumerate();
        let rows: Vec<Div> = rows.map(|(at, app)| self.show_app(at, app, cx)).collect();
        let rows = has_apps.then(|| {
            let all = div().flex().flex_col().child(show_heading(cx));
            all.children(rows)
        });
        let form = self.form.as_ref();
        // The user only has to say yes or no then.
        let proposals = self.show_proposals(cx);
        let form = form.filter(|form| proposals.is_empty() || !form.is_untouched(cx));
        let form = form.map(|form| form.show(self.browsers(), cx));
        let add = (self.form.is_none() && proposals.is_empty()).then(|| {
            let add = Button::new("add app").outline().small();
            let add = add.label(t!("web_apps.add").to_string());
            let add = add.on_click(cx.listener(|list, _, window, cx| {
                list.open_form(None, window, cx);
            }));
            div().flex().child(add)
        });
        div()
            .id("web-apps")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .w_full()
                    .max_w(rems(WIDEST_REMS))
                    .p_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .children(back)
                            .child(div().text_base().child(title.to_string())),
                    )
                    .children(problem)
                    .children(proposals)
                    .children(nothing)
                    .children(rows)
                    .children(form)
                    .children(add),
            )
    }
}
