//! The fields to add or change the setup of a web app.

use std::path::PathBuf;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{Selectable as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Focusable as _, IntoElement,
    ParentElement as _, PathPromptOptions, SharedString, Styled as _, Window, div, rems,
};
use offleash_core::settings::WebApp;
use offleash_core::web_apps::FoundBrowser;
use offleash_core::web_apps::setup::{SetupProblem, WrittenApp};
use rust_i18n::t;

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
        Self {
            replaced: replaced.map(|app| (app.repository.clone(), app.folder.clone())),
            proposal,
            fields: fields.into(),
            environment,
            browser: written.browser,
            problem: None,
        }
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
        is_new && self.written(cx).start.is_empty()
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
            let choice = self.show_browsers(browsers, cx).into_any_element();
            show_row(t!("web_apps.browser").to_string(), choice, cx)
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
            .child(show_ways_out(cx))
    }

    fn show_browsers(
        &self,
        browsers: &[FoundBrowser],
        cx: &Context<WebAppList>,
    ) -> impl IntoElement + use<> {
        let written: Vec<_> = browsers.iter().map(|one| one.written.clone()).collect();
        let is_known = written.contains(&self.browser);
        let any = Button::new("app any browser").label(t!("web_apps.any_browser").to_string());
        let buttons = browsers.iter().map(|browser| {
            let button = Button::new(SharedString::from(format!("app browser {}", browser.name)));
            let button = button.label(browser.name.clone());
            button.selected(browser.written == self.browser)
        });
        let choice = ButtonGroup::new("app browsers")
            .outline()
            .small()
            .child(any.selected(!is_known))
            .children(buttons)
            .on_click(cx.listener(move |list, clicked: &Vec<usize>, _, cx| {
                let (Some(place), Some(form)) = (clicked.first(), &mut list.form) else {
                    return;
                };
                // The first button is for any of them.
                let browser = place.checked_sub(1).map(|place| written[place].clone());
                form.browser = browser.unwrap_or_default();
                cx.notify();
            }));
        div().flex().child(choice)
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

fn show_ways_out(cx: &Context<WebAppList>) -> Div {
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
    let cancel = Button::new("close app form")
        .ghost()
        .small()
        .label(t!("web_apps.cancel").to_string())
        .on_click(cx.listener(|list, _, _, cx| list.close_form(cx)));
    div()
        .flex()
        .gap_2()
        .child(and_test)
        .child(only_save)
        .child(cancel)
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
