//! The web apps that the user set up, with the way to add, change and test one.

mod form;
mod proposals;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, EventEmitter, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, relative,
};
use offleash_core::page_requests::PageRequests;
use offleash_core::running::RunningError;
use offleash_core::running::progress::{Step, Working};
use offleash_core::settings::{Settings, SettingsError, SettingsFile, WebApp};
use offleash_core::web_apps::setup::{WrittenApp, write_command};
use offleash_core::web_apps::{FoundBrowser, PageProblem, TestedApp, WebApps, find_browsers};
use rust_i18n::t;

use crate::background::{BackgroundStore, run_in_background};
use crate::error_text::ErrorText as _;
use crate::web_pages::SharedWebApps;
use crate::web_pages::app_list::form::{AppForm, tell_setup_problem};
use crate::web_pages::app_list::proposals::forget_proposal;
use crate::web_pages::following::Following;
use crate::web_pages::pictures::tell_problem;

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
    },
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
    Busy(Entity<Following>),
    Works(Option<PageProblem>),
    Failed(SharedString, Entity<Following>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterSaving {
    Nothing,
    Test,
}

/// The user saved an app, and has nothing more to see in the list.
pub(super) struct SetUp;

impl EventEmitter<SetUp> for WebAppList {}

/// Also when the user stopped it.
pub(super) struct TestEnded;

impl EventEmitter<TestEnded> for WebAppList {}

pub struct WebAppList {
    listed: ListedApps,
    data_folder: PathBuf,
    settings: SettingsFile,
    running: Rc<BackgroundStore<WebApps>>,
    /// Null until they are read, or when there is a mistake in them.
    read: Option<Settings>,
    browsers: Vec<FoundBrowser>,
    /// Of agents. The user decides about them.
    proposals: Vec<WebApp>,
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
        let list = Self {
            listed,
            data_folder: data_folder.to_owned(),
            settings: SettingsFile::in_folder(data_folder),
            running: SharedWebApps::find(data_folder, cx),
            read: None,
            browsers: Vec::new(),
            proposals: Vec::new(),
            wants_test: None,
            last_tested: None,
            tests: HashMap::new(),
            form: None,
            removing: None,
            problem: None,
        };
        list.change_settings(|_| Ok(()), cx);
        list
    }

    /// Reads them again after the change.
    fn change_settings(
        &self,
        change: impl FnOnce(&SettingsFile) -> Result<(), SettingsError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let (file, data_folder) = (self.settings.clone(), self.data_folder.clone());
        let changing = run_in_background(cx, move || {
            change(&file)?;
            let settings = file.read()?;
            let browsers = find_browsers(&settings.rendering.web);
            // The apps can be changed just as well without them.
            let proposals = PageRequests::open(&data_folder).and_then(|one| one.proposals());
            Ok::<_, SettingsError>((settings, browsers, proposals.unwrap_or_default()))
        });
        cx.spawn(async move |list, cx| {
            let changed = changing.await;
            // The list can be closed in the meantime.
            let _ = list.update(cx, |list, cx| {
                match changed {
                    Ok((settings, browsers, proposals)) => {
                        list.read = Some(settings);
                        list.browsers = browsers;
                        list.proposals = proposals;
                        list.problem = None;
                        list.start_wanted_test(cx);
                    }
                    Err(error) => list.problem = Some(error.text().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apps(&self) -> impl Iterator<Item = &WebApp> {
        let apps = self.read.iter().flat_map(|one| &one.rendering.web.apps);
        apps.filter(|app| match &self.listed {
            ListedApps::All => true,
            ListedApps::Of { repository, .. } => app.repository == *repository,
        })
    }

    fn open_form(&mut self, app: Option<&WebApp>, window: &mut Window, cx: &mut Context<Self>) {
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
        self.form = None;
        cx.notify();
    }

    fn save_form(&mut self, after: AfterSaving, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            let (written, replaced) = (form.written(cx), form.replaced.clone());
            self.save(written, replaced, form.proposal.clone(), after, cx);
        }
    }

    /// `replaced` is null for a new app, and `proposal` when no agent filled it in.
    fn save(
        &self,
        written: WrittenApp,
        replaced: Option<AppPlace>,
        proposal: Option<WebApp>,
        after: AfterSaving,
        cx: &mut Context<Self>,
    ) {
        let saved_proposal = proposal.clone();
        let (file, data_folder) = (self.settings.clone(), self.data_folder.clone());
        let saving = run_in_background(cx, move || {
            let app = written.read().map_err(|error| tell_setup_problem(&error))?;
            let replaced = replaced.as_ref();
            let replaced = replaced.map(|(repository, folder)| (&**repository, &**folder));
            let saved = file.save_web_app(&app, replaced);
            if let (Ok(()), Some(proposal)) = (&saved, &proposal) {
                forget_proposal(&data_folder, proposal);
            }
            saved
                .and_then(|()| file.read())
                .map(|settings| (app, settings))
                .map_err(|error| error.text())
        });
        cx.spawn(async move |list, cx| {
            let saved = saving.await;
            let _ = list.update(cx, |list, cx| {
                match saved {
                    Ok((app, settings)) => {
                        list.read = Some(settings);
                        list.form = None;
                        list.proposals
                            .retain(|one| Some(one) != saved_proposal.as_ref());
                        // It was about the app from before.
                        list.tests.remove(&place_of(&app));
                        cx.set_global(SavedApps);
                        match after {
                            AfterSaving::Nothing => cx.emit(SetUp),
                            AfterSaving::Test => list.test(app, cx),
                        }
                    }
                    Err(problem) => match &mut list.form {
                        Some(form) => form.tell(problem.into()),
                        None => list.problem = Some(problem.into()),
                    },
                }
                cx.notify();
            });
        })
        .detach();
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
        let Some(settings) = &self.read else {
            return;
        };
        let most_lines = settings.rendering.web.shown_log_lines;
        let following = cx.new(|cx| {
            let last = [Step::TakingPictures];
            Following::new(working.clone(), &app, &last, most_lines, cx)
        });
        let busy = Test::Busy(following.clone());
        self.tests.insert(place.clone(), busy);
        self.last_tested = Some(place.clone());
        let root = match &self.listed {
            ListedApps::All => app.repository.clone(),
            ListedApps::Of { root, .. } => root.clone(),
        };
        let file = self.settings.clone();
        let testing = self.running.run(move |apps| {
            let settings = file.read().map_err(|error| error.text())?;
            let rendering = &settings.rendering;
            let limits = rendering.limits();
            let tested = apps.test(&root, &app, &rendering.web, limits, &working);
            match tested {
                Ok(TestedApp { problem }) => Ok(Some(problem)),
                Err(RunningError::Cancelled) => Ok(None),
                Err(error) => Err(error.text()),
            }
        });
        cx.spawn(async move |list, cx| {
            let tested: Result<Option<Option<PageProblem>>, String> = testing.await;
            let _ = list.update(cx, |list, cx| {
                match tested {
                    Ok(Some(problem)) => {
                        list.tests.insert(place, Test::Works(problem));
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

    fn show_app(&self, number: usize, app: &WebApp, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let test = self.tests.get(&place_of(app));
        let (status, color) = match test {
            None => (t!("web_apps.not_tested"), theme.muted_foreground),
            Some(Test::Busy(_)) => (t!("web_apps.testing"), theme.muted_foreground),
            Some(Test::Works(None)) => (t!("web_apps.works"), theme.success),
            Some(Test::Works(Some(_))) => (t!("web_apps.works_with_problem"), theme.warning),
            Some(Test::Failed(..)) => (t!("web_apps.failed"), theme.danger),
        };
        let name = name_of(app);
        let browser = self.browsers.iter().find(|one| one.written == app.browser);
        let browser = browser.map_or_else(
            || match app.browser.as_str() {
                "" => t!("web_apps.any_browser").to_string(),
                other => other.to_owned(),
            },
            |browser| browser.name.clone(),
        );
        let start = div().font_family(theme.mono_font_family.clone());
        let start = start.truncate().child(write_command(&app.start));
        let cells = [
            div().truncate().child(name),
            start,
            div().truncate().child(app.address.clone()),
            div().truncate().child(app.pages.join(", ")),
            div().truncate().child(browser),
            div().text_color(color).child(status.to_string()),
        ];
        let row = show_columns(cells, self.show_work(number, app, cx));
        let below = match test {
            Some(Test::Busy(following)) => Some(div().child(following.clone())),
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
        let is_busy = matches!(self.tests.get(&place), Some(Test::Busy(_)));
        let (tested, edited) = (app.clone(), app.clone());
        let test = Button::new(("test app", number))
            .outline()
            .xsmall()
            .label(t!("web_apps.test").to_string())
            .tooltip(t!("web_apps.test_hint").to_string())
            .disabled(is_busy)
            .on_click(cx.listener(move |list, _, _, cx| list.test(tested.clone(), cx)));
        let edit = Button::new(("edit app", number))
            .ghost()
            .xsmall()
            .label(t!("web_apps.edit").to_string())
            .on_click(cx.listener(move |list, _, window, cx| {
                list.open_form(Some(&edited), window, cx);
            }));
        let is_sure = self.removing.as_ref() == Some(&place);
        let text = if is_sure {
            t!("web_apps.surely_remove")
        } else {
            t!("web_apps.remove")
        };
        let remove = Button::new(("remove app", number)).xsmall();
        let remove = if is_sure {
            remove.danger()
        } else {
            remove.ghost()
        };
        let remove = remove
            .label(text.to_string())
            .on_click(cx.listener(move |list, _, _, cx| {
                if list.removing.as_ref() == Some(&place) {
                    list.remove(place.clone(), cx);
                } else {
                    list.removing = Some(place.clone());
                    cx.notify();
                }
            }));
        div().flex().gap_1().child(test).child(edit).child(remove)
    }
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
        let is_of_review = matches!(self.listed, ListedApps::Of { .. });
        // There is nothing else to do here then.
        if is_of_review && self.read.is_some() && !has_apps && self.form.is_none() {
            self.open_form(None, window, cx);
        }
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
        let form = form.map(|form| form.show(&self.browsers, cx));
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
                    .p_4()
                    .child(div().text_base().child(title.to_string()))
                    .children(problem)
                    .children(proposals)
                    .children(nothing)
                    .children(rows)
                    .children(form)
                    .children(add),
            )
    }
}
