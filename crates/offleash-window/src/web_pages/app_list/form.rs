//! The fields to add or change the setup of a web app.

use std::borrow::Cow;
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Focusable as _, IntoElement,
    ParentElement as _, PathPromptOptions, SharedString, Styled as _, Window, div, rems,
};
use offleash_core::settings::WebApp;
use offleash_core::web_apps::FoundBrowser;
use offleash_core::web_apps::setup::{Mistake, SetupField, SetupProblem, WrittenApp};
use rust_i18n::t;

use crate::browser_choice::show_browser_choice;
use crate::web_pages::app_list::{AfterSaving, WebAppList};

const LABEL_WIDTH_REMS: f32 = 13.;
const NAME_WIDTH_REMS: f32 = 14.;
const MOST_VALUES_IN_SIGHT: usize = 8;

/// In the order of the form, except the environment, which has more than one line.
const FIELDS: [SetupField; 15] = [
    SetupField::Repository,
    SetupField::Install,
    SetupField::Start,
    SetupField::Address,
    SetupField::Pages,
    SetupField::DeployedBefore,
    SetupField::BeforeName,
    SetupField::DeployedNow,
    SetupField::NowName,
    SetupField::CommitPage,
    SetupField::Folder,
    SetupField::InstallWhenChanged,
    SetupField::Build,
    SetupField::BuildWhenChanged,
    SetupField::BuiltFolders,
];

/// Most apps run without them, so they are out of sight at first.
fn is_extra(field: SetupField) -> bool {
    match field {
        SetupField::Repository
        | SetupField::Install
        | SetupField::Start
        | SetupField::Address
        | SetupField::Pages => false,
        SetupField::DeployedBefore
        | SetupField::DeployedNow
        | SetupField::BeforeName
        | SetupField::NowName
        | SetupField::CommitPage
        | SetupField::Folder
        | SetupField::InstallWhenChanged
        | SetupField::Build
        | SetupField::BuildWhenChanged
        | SetupField::BuiltFolders
        | SetupField::Environment => true,
    }
}

/// The name of a deployed version is in the same row as its address.
fn name_beside(field: SetupField) -> Option<SetupField> {
    match field {
        SetupField::DeployedBefore => Some(SetupField::BeforeName),
        SetupField::DeployedNow => Some(SetupField::NowName),
        _ => None,
    }
}

fn show_input(field: SetupField, input: &Entity<InputState>) -> Input {
    Input::new(input)
        .id(SharedString::from(format!("app {field:?}")))
        .small()
        .aria_label(texts_of(field).name)
}

/// `is_started` is whether Offleash starts a version of the app.
fn is_needed(field: SetupField, is_started: bool) -> bool {
    match field {
        SetupField::Repository => true,
        SetupField::Start | SetupField::Address => is_started,
        _ => false,
    }
}

fn is_command(field: SetupField) -> bool {
    use SetupField::{Build, Install, Start};
    matches!(field, Install | Build | Start)
}

struct FieldTexts {
    name: String,
    /// Shown while it is empty.
    example: String,
    hint: String,
}

fn with_hint(name: Cow<str>, example: Cow<str>, hint: Cow<str>) -> FieldTexts {
    FieldTexts {
        name: name.into_owned(),
        example: example.into_owned(),
        hint: hint.into_owned(),
    }
}

/// For a field in the row of another one, which has the hint.
fn without_hint(name: Cow<str>, example: Cow<str>) -> FieldTexts {
    with_hint(name, example, Cow::Borrowed(""))
}

fn texts_of(field: SetupField) -> FieldTexts {
    match field {
        SetupField::Repository => with_hint(
            t!("web_apps.repository"),
            t!("web_apps.repository_example"),
            t!("web_apps.repository_hint"),
        ),
        SetupField::Folder => with_hint(
            t!("web_apps.folder"),
            t!("web_apps.folder_example"),
            t!("web_apps.folder_hint"),
        ),
        SetupField::Install => with_hint(
            t!("web_apps.install"),
            t!("web_apps.install_example"),
            t!("web_apps.install_hint"),
        ),
        SetupField::InstallWhenChanged => with_hint(
            t!("web_apps.install_when"),
            t!("web_apps.install_when_example"),
            t!("web_apps.install_when_hint"),
        ),
        SetupField::Build => with_hint(
            t!("web_apps.build"),
            t!("web_apps.build_example"),
            t!("web_apps.build_hint"),
        ),
        SetupField::BuildWhenChanged => with_hint(
            t!("web_apps.build_when"),
            t!("web_apps.build_when_example"),
            t!("web_apps.build_when_hint"),
        ),
        SetupField::BuiltFolders => with_hint(
            t!("web_apps.built_folders"),
            t!("web_apps.built_folders_example"),
            t!("web_apps.built_folders_hint"),
        ),
        SetupField::Start => with_hint(
            t!("web_apps.start"),
            t!("web_apps.start_example"),
            t!("web_apps.start_hint"),
        ),
        SetupField::Environment => with_hint(
            t!("web_apps.environment"),
            t!("web_apps.environment_example"),
            t!("web_apps.environment_hint"),
        ),
        SetupField::Address => with_hint(
            t!("web_apps.address"),
            t!("web_apps.address_example"),
            t!("web_apps.address_hint"),
        ),
        SetupField::Pages => with_hint(
            t!("web_apps.pages"),
            t!("web_apps.pages_example"),
            t!("web_apps.pages_hint"),
        ),
        SetupField::DeployedBefore => with_hint(
            t!("web_apps.deployed_before"),
            t!("web_apps.deployed_before_example"),
            t!("web_apps.deployed_before_hint"),
        ),
        SetupField::DeployedNow => with_hint(
            t!("web_apps.deployed_now"),
            t!("web_apps.deployed_now_example"),
            t!("web_apps.deployed_now_hint"),
        ),
        SetupField::BeforeName => without_hint(
            t!("web_apps.before_name"),
            t!("web_apps.before_name_example"),
        ),
        SetupField::NowName => {
            without_hint(t!("web_apps.now_name"), t!("web_apps.now_name_example"))
        }
        SetupField::CommitPage => with_hint(
            t!("web_apps.commit_page"),
            t!("web_apps.commit_page_example"),
            t!("web_apps.commit_page_hint"),
        ),
    }
}

fn text_of(field: SetupField, app: &mut WrittenApp) -> &mut String {
    match field {
        SetupField::Repository => &mut app.repository,
        SetupField::Folder => &mut app.folder,
        SetupField::Install => &mut app.install,
        SetupField::InstallWhenChanged => &mut app.install_when_changed,
        SetupField::Build => &mut app.build,
        SetupField::BuildWhenChanged => &mut app.build_when_changed,
        SetupField::BuiltFolders => &mut app.built_folders,
        SetupField::Start => &mut app.start,
        SetupField::Environment => &mut app.environment,
        SetupField::Address => &mut app.address,
        SetupField::Pages => &mut app.pages,
        SetupField::DeployedBefore => &mut app.deployed_before,
        SetupField::DeployedNow => &mut app.deployed_now,
        SetupField::BeforeName => &mut app.before_name,
        SetupField::NowName => &mut app.now_name,
        SetupField::CommitPage => &mut app.commit_page,
    }
}

pub(super) struct AppForm {
    /// The app that this one takes the place of. Null for a new one.
    pub(super) replaced: Option<(PathBuf, String)>,
    /// What an agent filled in. Null when the user does it.
    pub(super) proposal: Option<WebApp>,
    fields: Vec<(SetupField, Entity<InputState>)>,
    environment: Entity<TextareaState>,
    /// As the settings write it. Empty for the same as the others.
    browser: String,
    /// What is not about one field.
    problem: Option<SharedString>,
    mistakes: Vec<Mistake>,
    shows_extra: bool,
    /// Before the user changed anything.
    first: WrittenApp,
    has_tried_to_cancel: bool,
}

impl AppForm {
    pub(super) fn new(
        mut written: WrittenApp,
        replaced: Option<&WebApp>,
        proposal: Option<WebApp>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let mut extra = FIELDS.into_iter().chain([SetupField::Environment]);
        // Who filled one in has to see it.
        let shows_extra = !written.browser.is_empty()
            || extra.any(|field| is_extra(field) && !text_of(field, &mut written).is_empty());
        let fields = FIELDS.map(|field| {
            let value = std::mem::take(text_of(field, &mut written));
            let example = texts_of(field).example;
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(example));
            input.update(cx, |input, cx| input.set_value(value, window, cx));
            (field, input)
        });
        let environment = cx.new(|cx| {
            let input = TextareaState::new(window, cx).auto_grow(2, MOST_VALUES_IN_SIGHT);
            input.placeholder(texts_of(SetupField::Environment).example)
        });
        environment.update(cx, |input, cx| {
            input.insert(written.environment, window, cx);
        });
        let empty = fields
            .iter()
            .find(|(field, input)| !is_extra(*field) && input.read(cx).value().is_empty());
        if let Some((_, input)) = empty.or(fields.first()) {
            input.focus_handle(cx).focus(window, cx);
        }
        let mut form = Self {
            replaced: replaced.map(|app| (app.repository.clone(), app.folder.clone())),
            proposal,
            fields: fields.into(),
            environment,
            browser: written.browser,
            problem: None,
            mistakes: Vec::new(),
            shows_extra,
            first: WrittenApp::default(),
            has_tried_to_cancel: false,
        };
        // A field can show a text in another way than it got it.
        form.first = form.written(cx);
        form
    }

    pub(super) fn written(&self, cx: &App) -> WrittenApp {
        let mut written = WrittenApp {
            environment: self.environment.read(cx).value().to_string(),
            browser: self.browser.clone(),
            ..Default::default()
        };
        for (field, input) in &self.fields {
            *text_of(*field, &mut written) = input.read(cx).value().to_string();
        }
        written
    }

    /// A new one that the user did not start with.
    pub(super) fn is_untouched(&self, cx: &App) -> bool {
        let is_new = self.replaced.is_none() && self.proposal.is_none();
        is_new && !self.has_changes(cx)
    }

    /// Whether the user would lose something without it.
    pub(super) fn has_changes(&self, cx: &App) -> bool {
        self.written(cx) != self.first
    }

    /// The first time it only warns, when there is something to lose.
    pub(super) fn try_to_cancel(&mut self, cx: &App) -> bool {
        let may_cancel = self.has_tried_to_cancel || !self.has_changes(cx);
        self.has_tried_to_cancel = true;
        may_cancel
    }

    pub(super) fn tell(&mut self, problem: SharedString) {
        self.problem = Some(problem);
        self.mistakes.clear();
    }

    pub(super) fn tell_mistakes(&mut self, mistakes: Vec<Mistake>) {
        self.problem = None;
        self.shows_extra |= mistakes.iter().any(|mistake| is_extra(mistake.field));
        self.mistakes = mistakes;
    }

    pub(super) fn show(&self, browsers: &[FoundBrowser], cx: &Context<WebAppList>) -> Div {
        let theme = cx.theme();
        let fields = |extra: bool| {
            let fields = self.fields.iter();
            let fields = fields.filter(move |(field, _)| is_extra(*field) == extra);
            let is_beside = |field| matches!(field, SetupField::BeforeName | SetupField::NowName);
            let fields = fields.filter(move |(field, _)| !is_beside(*field));
            fields.map(|(field, input)| self.show_field(*field, input, cx))
        };
        let shows_extra = self.shows_extra;
        let extra = shows_extra.then(|| {
            let values = Textarea::new(&self.environment).aria_label(t!("web_apps.environment"));
            let code = theme.mono_font_family.clone();
            let values = div().font_family(code).child(values);
            let values = self.show_row(SetupField::Environment, values.into_any_element(), cx);
            let all = div().flex().flex_col().gap_3().child(values);
            all.children(fields(true))
                .children(self.show_browsers(browsers, cx))
        });
        let more = Button::new("more app fields")
            .ghost()
            .small()
            .icon(if shows_extra {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .label(t!("web_apps.more").to_string())
            .on_click(cx.listener(move |list: &mut WebAppList, _, _, cx| {
                if let Some(form) = &mut list.form {
                    form.shows_extra = !shows_extra;
                    cx.notify();
                }
            }));
        let problem = self.problem.clone();
        let problem = problem.or_else(|| {
            let has_mistakes = !self.mistakes.is_empty();
            has_mistakes.then(|| t!("web_apps.mistakes").to_string().into())
        });
        let problem = problem.map(|text| div().text_color(theme.danger).child(text));
        let hint = div().whitespace_normal();
        let hint = hint.child(t!("web_apps.form_hint").to_string());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(hint.text_color(theme.muted_foreground))
            .children(fields(false))
            .child(div().flex().child(more))
            .children(extra)
            .children(problem)
            .child(self.show_ways_out(cx))
    }

    fn show_field(
        &self,
        field: SetupField,
        input: &Entity<InputState>,
        cx: &Context<WebAppList>,
    ) -> Div {
        let shown = show_input(field, input);
        let shown = div().flex_1().min_w_0().child(shown);
        let shown = if is_command(field) {
            shown.font_family(cx.theme().mono_font_family.clone())
        } else {
            shown
        };
        let choose = (field == SetupField::Repository).then(|| {
            Button::new("choose app repository")
                .outline()
                .small()
                .label(t!("web_apps.choose_folder").to_string())
                .on_click(cx.listener(|list, _, window, cx| {
                    list.choose_repository(window, cx);
                }))
        });
        let beside = name_beside(field)
            .and_then(|name| self.fields.iter().find(|(field, _)| *field == name))
            .map(|(field, input)| {
                let name = div().w(rems(NAME_WIDTH_REMS)).flex_none();
                name.child(show_input(*field, input))
            });
        let shown = div().flex().gap_2().child(shown);
        let shown = shown.children(beside).children(choose);
        self.show_row(field, shown.into_any_element(), cx)
    }

    /// Null when there is nothing to choose.
    fn show_browsers(&self, browsers: &[FoundBrowser], cx: &Context<WebAppList>) -> Option<Div> {
        (browsers.len() > 1).then(|| {
            let any = t!("web_apps.any_browser").to_string();
            let choose = cx.listener(|list: &mut WebAppList, browser: &String, _, cx| {
                if let Some(form) = &mut list.form {
                    form.browser.clone_from(browser);
                    cx.notify();
                }
            });
            let choice = show_browser_choice("app ", browsers, &self.browser, any, choose);
            let name = t!("web_apps.browser").to_string();
            show_named(name, div().child(choice), cx)
        })
    }

    /// With what it is for, and what is wrong with it.
    fn show_row(&self, field: SetupField, input: AnyElement, cx: &App) -> Div {
        let theme = cx.theme();
        let FieldTexts { name, hint, .. } = texts_of(field);
        let written = self.written(cx);
        let addresses = [&written.deployed_before, &written.deployed_now];
        let is_started = addresses.iter().any(|address| address.trim().is_empty());
        let name = if is_needed(field, is_started) {
            t!("web_apps.needed", name = name).to_string()
        } else {
            name
        };
        let mut mistakes = self.mistakes.iter();
        let mistake = mistakes.find(|mistake| mistake.field == field);
        let below = mistake.map_or_else(
            || div().text_color(theme.muted_foreground).child(hint),
            |mistake| {
                let text = tell_setup_problem(&mistake.problem);
                div().text_color(theme.danger).child(text)
            },
        );
        let below = below.text_xs().whitespace_normal();
        let row = div().flex().flex_col().gap_1().child(input).child(below);
        show_named(name, row, cx)
    }

    fn show_ways_out(&self, cx: &Context<WebAppList>) -> Div {
        let save = |after: AfterSaving| {
            cx.listener(move |list: &mut WebAppList, _, _, cx| list.save_form(after, cx))
        };
        let and_test = Button::new("save and test app")
            .primary()
            .small()
            .label(t!("web_apps.save_and_test").to_string())
            .on_click(save(AfterSaving::Test));
        let only_save = Button::new("save app")
            .outline()
            .small()
            .label(t!("web_apps.save").to_string())
            .on_click(save(AfterSaving::Nothing));
        let cancel = Button::new("close app form").small();
        let cancel = if self.has_tried_to_cancel {
            cancel
                .danger()
                .label(t!("web_apps.surely_cancel").to_string())
        } else {
            cancel.ghost().label(t!("web_apps.cancel").to_string())
        };
        let cancel = cancel.on_click(cx.listener(|list, _, _, cx| list.close_form(cx)));
        div()
            .flex()
            .gap_2()
            .child(and_test)
            .child(only_save)
            .child(cancel)
    }
}

fn show_named(name: String, field: Div, cx: &App) -> Div {
    let name = div()
        .w(rems(LABEL_WIDTH_REMS))
        .flex_none()
        .pt_1()
        .text_color(cx.theme().muted_foreground)
        .child(name);
    let field = field.flex_1().min_w_0();
    div().flex().gap_3().child(name).child(field)
}

impl WebAppList {
    fn choose_repository(&self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("inbox.choose_repository").to_string().into()),
        });
        cx.spawn_in(window, async move |list, cx| {
            let chosen = chosen.await;
            let _ = list.update_in(cx, |list, window, cx| {
                let Some(form) = &mut list.form else {
                    return;
                };
                match chosen {
                    Ok(Ok(Some(folders))) => {
                        let field = form
                            .fields
                            .iter()
                            .find(|one| one.0 == SetupField::Repository);
                        if let (Some((_, field)), Some(folder)) = (field, folders.first()) {
                            let folder = folder.display().to_string();
                            field.update(cx, |field, cx| field.set_value(folder, window, cx));
                        }
                    }
                    // Such as a Linux desktop without a window to choose files.
                    Ok(Err(reason)) => {
                        let text = t!("inbox.no_folder_window", reason = reason).to_string();
                        form.tell(text.into());
                    }
                    Ok(Ok(None)) | Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
}

pub(super) fn tell_setup_problem(problem: &SetupProblem) -> String {
    match problem {
        SetupProblem::NoRepository(folder) => t!("web_apps.no_repository", folder = folder),
        SetupProblem::NotInGit(folder) => t!("web_apps.not_in_git", folder = folder),
        SetupProblem::LeadsOut(path) => t!("web_apps.leads_out", path = path),
        SetupProblem::NoName(path) => t!("web_apps.no_name", path = path),
        SetupProblem::NoStart => t!("web_apps.no_start"),
        SetupProblem::NoPort => t!("web_apps.no_port"),
        SetupProblem::NoAddress => t!("web_apps.no_address"),
        SetupProblem::NotOnlyAddress(address) => {
            t!("web_apps.not_only_address", address = address)
        }
        SetupProblem::NoPage(page) => t!("web_apps.no_page", page = page),
        SetupProblem::OpenQuote(text) => t!("web_apps.open_quote", text = text),
        SetupProblem::NoValue(line) => t!("web_apps.no_value", line = line),
        SetupProblem::Pattern(reason) => t!("web_apps.wrong_pattern", reason = reason),
    }
    .to_string()
}
