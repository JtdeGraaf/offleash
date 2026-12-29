//! The fields to add or change the setup of a web app.

use std::path::PathBuf;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Focusable as _, IntoElement,
    ParentElement as _, PathPromptOptions, SharedString, Styled as _, Window, div, rems,
};
use offleash_core::settings::WebApp;
use offleash_core::web_apps::FoundBrowser;
use offleash_core::web_apps::setup::{SetupProblem, WrittenApp};
use rust_i18n::t;

use crate::browser_choice::show_browser_choice;
use crate::web_pages::app_list::{AfterSaving, WebAppList};

const LABEL_WIDTH_REMS: f32 = 13.;
const MOST_VALUES_IN_SIGHT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Repository,
    Folder,
    Install,
    InstallWhenChanged,
    Build,
    BuildWhenChanged,
    BuiltFolders,
    Start,
    Address,
    Pages,
}

impl Field {
    /// In the order of the form.
    const ALL: [Self; 10] = [
        Self::Repository,
        Self::Folder,
        Self::Install,
        Self::InstallWhenChanged,
        Self::Build,
        Self::BuildWhenChanged,
        Self::BuiltFolders,
        Self::Start,
        Self::Address,
        Self::Pages,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Repository => "app repository",
            Self::Folder => "app folder",
            Self::Install => "app install",
            Self::InstallWhenChanged => "app install when",
            Self::Build => "app build",
            Self::BuildWhenChanged => "app build when",
            Self::BuiltFolders => "app built folders",
            Self::Start => "app start",
            Self::Address => "app address",
            Self::Pages => "app pages",
        }
    }

    fn name(self) -> String {
        match self {
            Self::Repository => t!("web_apps.repository"),
            Self::Folder => t!("web_apps.folder"),
            Self::Install => t!("web_apps.install"),
            Self::InstallWhenChanged => t!("web_apps.install_when"),
            Self::Build => t!("web_apps.build"),
            Self::BuildWhenChanged => t!("web_apps.build_when"),
            Self::BuiltFolders => t!("web_apps.built_folders"),
            Self::Start => t!("web_apps.start"),
            Self::Address => t!("web_apps.address"),
            Self::Pages => t!("web_apps.pages"),
        }
        .to_string()
    }

    /// Shown while it is empty.
    fn example(self) -> String {
        match self {
            Self::Repository => t!("web_apps.repository_example"),
            Self::Folder => t!("web_apps.folder_example"),
            Self::Install => t!("web_apps.install_example"),
            Self::InstallWhenChanged => t!("web_apps.install_when_example"),
            Self::Build => t!("web_apps.build_example"),
            Self::BuildWhenChanged => t!("web_apps.build_when_example"),
            Self::BuiltFolders => t!("web_apps.built_folders_example"),
            Self::Start => t!("web_apps.start_example"),
            Self::Address => t!("web_apps.address_example"),
            Self::Pages => t!("web_apps.pages_example"),
        }
        .to_string()
    }

    fn of(self, app: &mut WrittenApp) -> &mut String {
        match self {
            Self::Repository => &mut app.repository,
            Self::Folder => &mut app.folder,
            Self::Install => &mut app.install,
            Self::InstallWhenChanged => &mut app.install_when_changed,
            Self::Build => &mut app.build,
            Self::BuildWhenChanged => &mut app.build_when_changed,
            Self::BuiltFolders => &mut app.built_folders,
            Self::Start => &mut app.start,
            Self::Address => &mut app.address,
            Self::Pages => &mut app.pages,
        }
    }
}

pub(super) struct AppForm {
    /// The app that this one takes the place of. Null for a new one.
    pub(super) replaced: Option<(PathBuf, String)>,
    /// What an agent filled in. Null when the user does it.
    pub(super) proposal: Option<WebApp>,
    fields: Vec<(Field, Entity<InputState>)>,
    environment: Entity<TextareaState>,
    /// As the settings write it. Empty for the same as the others.
    browser: String,
    problem: Option<SharedString>,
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
        let fields = Field::ALL.map(|field| {
            let value = std::mem::take(field.of(&mut written));
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(field.example()));
            input.update(cx, |input, cx| input.set_value(value, window, cx));
            (field, input)
        });
        let environment = cx.new(|cx| {
            let input = TextareaState::new(window, cx).auto_grow(2, MOST_VALUES_IN_SIGHT);
            input.placeholder(t!("web_apps.environment_example").to_string())
        });
        environment.update(cx, |input, cx| {
            input.insert(written.environment, window, cx);
        });
        let empty = fields
            .iter()
            .find(|(_, input)| input.read(cx).value().is_empty());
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
            *field.of(&mut written) = input.read(cx).value().to_string();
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
    }

    pub(super) fn show(&self, browsers: &[FoundBrowser], cx: &Context<WebAppList>) -> Div {
        let code = cx.theme().mono_font_family.clone();
        let rows = self.fields.iter().map(|(field, input)| {
            let shown = Input::new(input)
                .id(field.id())
                .small()
                .aria_label(field.name());
            let shown = div().flex_1().min_w_0().child(shown);
            let shown = match field {
                Field::Install | Field::Build | Field::Start => shown.font_family(code.clone()),
                _ => shown,
            };
            let choose = (*field == Field::Repository).then(|| {
                Button::new("choose app repository")
                    .outline()
                    .small()
                    .label(t!("web_apps.choose_folder").to_string())
                    .on_click(cx.listener(|list, _, window, cx| {
                        list.choose_repository(window, cx);
                    }))
            });
            let shown = div().flex().gap_2().child(shown).children(choose);
            show_row(field.name(), shown.into_any_element(), cx)
        });
        let (before, after): (Vec<_>, Vec<_>) = rows
            .zip(Field::ALL)
            .partition(|(_, field)| *field != Field::Address && *field != Field::Pages);
        let values = Textarea::new(&self.environment).aria_label(t!("web_apps.environment"));
        let values = div().font_family(code).child(values);
        let values = show_row(
            t!("web_apps.environment").to_string(),
            values.into_any_element(),
            cx,
        );
        let browser = (browsers.len() > 1).then(|| {
            let any = t!("web_apps.any_browser").to_string();
            let choose = cx.listener(|list: &mut WebAppList, browser: &String, _, cx| {
                if let Some(form) = &mut list.form {
                    form.browser.clone_from(browser);
                    cx.notify();
                }
            });
            let choice = show_browser_choice("app ", browsers, &self.browser, any, choose);
            let name = t!("web_apps.browser").to_string();
            show_row(name, choice.into_any_element(), cx)
        });
        let problem = self.problem.clone();
        let problem = problem.map(|text| div().text_color(cx.theme().danger).child(text));
        let hint = div().whitespace_normal();
        let hint = hint.child(t!("web_apps.form_hint").to_string());
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(hint.text_color(cx.theme().muted_foreground))
            .children(before.into_iter().map(|(row, _)| row))
            .child(values)
            .children(after.into_iter().map(|(row, _)| row))
            .children(browser)
            .children(problem)
            .child(self.show_ways_out(cx))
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

fn show_row(name: String, field: AnyElement, cx: &App) -> Div {
    let name = div()
        .w(rems(LABEL_WIDTH_REMS))
        .flex_none()
        .pt_1()
        .text_color(cx.theme().muted_foreground)
        .child(name);
    let field = div().flex_1().min_w_0().child(field);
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
                        let field = form.fields.iter().find(|one| one.0 == Field::Repository);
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
        SetupProblem::NoPage(page) => t!("web_apps.no_page", page = page),
        SetupProblem::OpenQuote(text) => t!("web_apps.open_quote", text = text),
        SetupProblem::NoValue(line) => t!("web_apps.no_value", line = line),
        SetupProblem::Pattern(reason) => t!("web_apps.wrong_pattern", reason = reason),
    }
    .to_string()
}
