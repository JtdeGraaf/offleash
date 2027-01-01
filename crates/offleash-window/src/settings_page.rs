//! The page behind the gear: a list of parts on the left, and the settings of one part on the right.

mod keys;
mod setting;

use std::mem::take;
use std::path::{Path, PathBuf};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch as SwitchButton;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, FontWeight,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, actions, div, rems,
};
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::updates::{current_version, fill_in_problem_link};
use offleash_core::web_apps::{FoundBrowser, find_browsers};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::browser_choice::show_browser_choice;
use crate::error_text::ErrorText as _;
use crate::grid::{Grid, Width, line_color, show_grid, show_grid_row};
use crate::notes::NoteList;
use crate::sections::WIDEST_REMS;
use crate::settings_page::keys::{all_keys, find_keys, show_keys};
use crate::settings_page::setting::{Section, Setting, Switch, TextSetting};
use crate::side_panel::{show_row, show_row_button};
use crate::web_pages::{ListedApps, WebAppList};

actions!(settings_page, [LeaveSettings]);

const KEY_CONTEXT: &str = "SettingsPage";
const LIST_REMS: f32 = 15.;
const TEXT_REMS: f32 = 20.;
const NUMBER_REMS: f32 = 6.;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", LeaveSettings, Some(KEY_CONTEXT))]);
}

pub struct SettingsPage {
    data_folder: PathBuf,
    section: Section,
    search: Entity<InputState>,
    /// The search gets the keys as soon as it is on screen.
    was_entered: bool,
    /// Null until they are read.
    read: Option<ReadSettings>,
    fields: Vec<Field>,
    /// The fields don't have what was read yet.
    is_filling: bool,
    /// Null until the user looks at them.
    notes: Option<Entity<NoteList>>,
    web_apps: Option<Entity<WebAppList>>,
    /// Why the settings can't be read or saved.
    problem: Option<SharedString>,
}

struct ReadSettings {
    settings: Settings,
    /// Those on this PC.
    browsers: Vec<FoundBrowser>,
}

struct Field {
    setting: TextSetting,
    input: Entity<InputState>,
    /// As it was last filled in or saved.
    saved: SharedString,
    /// What is wrong with what the user typed.
    problem: Option<SharedString>,
}

/// The user is done here.
pub struct SettingsLeft;

impl EventEmitter<SettingsLeft> for SettingsPage {}

/// Whether to look for new versions from now on.
pub struct UpdatesChosen(pub bool);

impl EventEmitter<UpdatesChosen> for SettingsPage {}

impl SettingsPage {
    pub fn new(data_folder: &Path, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("settings.search").to_string()));
        cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let fields = TextSetting::ALL.map(|setting| {
            let input = cx.new(|cx| InputState::new(window, cx));
            cx.subscribe(&input, move |page, _, event, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => page.save_text(setting, cx),
                InputEvent::Change | InputEvent::Focus => {}
            })
            .detach();
            Field {
                setting,
                input,
                saved: SharedString::default(),
                problem: None,
            }
        });
        Self {
            data_folder: data_folder.to_owned(),
            section: Section::General,
            search,
            was_entered: false,
            read: None,
            fields: fields.into(),
            is_filling: false,
            notes: None,
            web_apps: None,
            problem: None,
        }
    }

    /// The user or an agent can have changed something in the meantime.
    pub fn enter(&mut self, cx: &mut Context<Self>) {
        self.was_entered = true;
        self.change(|_| Ok(()), |_, _| {}, cx);
        if let Some(notes) = &self.notes {
            notes.update(cx, |list, cx| list.read_again(cx));
        }
        if let Some(apps) = &self.web_apps {
            apps.update(cx, |list, cx| list.read_again(cx));
        }
    }

    /// What the user typed stays for the next time.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        for setting in TextSetting::ALL {
            self.save_text(setting, cx);
        }
        if let Some(notes) = &self.notes {
            notes.update(cx, |list, _| list.leave());
        }
        if let Some(apps) = &self.web_apps {
            apps.update(cx, |list, cx| list.leave(cx));
        }
    }

    /// Reads them again after the change. The reasons are for the reader.
    fn change(
        &self,
        change: impl FnOnce(&SettingsFile) -> Result<(), String> + Send + 'static,
        finish: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let file = SettingsFile::in_folder(&self.data_folder);
        let changing = run_in_background(cx, move || {
            change(&file)?;
            let settings = file.read().map_err(|error| error.text())?;
            let browsers = find_browsers(&settings.rendering.web);
            Ok::<_, String>(ReadSettings { settings, browsers })
        });
        cx.spawn(async move |page, cx| {
            let changed = changing.await;
            // The window can be closed in the meantime.
            let _ = page.update(cx, |page, cx| {
                match changed {
                    Ok(read) => {
                        (page.read, page.problem, page.is_filling) = (Some(read), None, true);
                        finish(page, cx);
                    }
                    Err(problem) => page.problem = Some(problem.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn turn(&self, switch: Switch, is_on: bool, cx: &mut Context<Self>) {
        let finish = move |_: &mut Self, cx: &mut Context<Self>| match switch {
            Switch::CheckForUpdates => cx.emit(UpdatesChosen(is_on)),
            // The next one looks at the settings itself.
            Switch::ShowNotifications | Switch::AskForExplanations => {}
        };
        self.change(move |file| switch.save(file, is_on), finish, cx);
    }

    /// Does nothing when the user left it as it was.
    fn save_text(&mut self, setting: TextSetting, cx: &mut Context<Self>) {
        let Some(field) = self.fields.iter_mut().find(|one| one.setting == setting) else {
            return;
        };
        let text = field.input.read(cx).value();
        if text == field.saved {
            field.problem = None;
            cx.notify();
            return;
        }
        let file = SettingsFile::in_folder(&self.data_folder);
        let typed = text.clone();
        let saving = run_in_background(cx, move || setting.save(&file, &typed));
        cx.spawn(async move |page, cx| {
            let saved = saving.await;
            let _ = page.update(cx, |page, cx| {
                let field = page.fields.iter_mut().find(|one| one.setting == setting);
                if let Some(field) = field {
                    field.problem = saved.as_ref().err().map(SharedString::from);
                    if saved.is_ok() {
                        field.saved = text;
                    }
                }
                if saved.is_ok() {
                    page.change(|_| Ok(()), |_, _| {}, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Never over something that the user is typing.
    fn fill_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(read) = self.read.as_ref().filter(|_| self.is_filling) else {
            return;
        };
        self.is_filling = false;
        for field in &mut self.fields {
            let text = SharedString::from(field.setting.read(&read.settings));
            if field.input.read(cx).value() == field.saved && field.saved != text {
                field.saved = text.clone();
                field
                    .input
                    .update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
    }

    fn choose_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        cx.notify();
    }

    /// In small letters.
    fn searched(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_lowercase()
    }

    fn open_file(&self, cx: &mut Context<Self>) {
        let file = SettingsFile::in_folder(&self.data_folder);
        let making = run_in_background(cx, move || file.make_file().map(ToOwned::to_owned));
        cx.spawn(async move |page, cx| {
            let made = making.await;
            let _ = page.update(cx, |page, cx| match made {
                Ok(file) => cx.open_with_system(&file),
                Err(error) => {
                    page.problem = Some(error.text().into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn show_list(&self, search: &str, cx: &Context<Self>) -> Div {
        let found = Section::ALL
            .into_iter()
            .filter(|section| section.has(search));
        let rows = found.map(|section| {
            let is_shown = search.is_empty() && section == self.section;
            let button = show_row_button(section.id(), div().child(section.title()), cx);
            let button = button.on_click(cx.listener(move |page, _, window, cx| {
                page.choose_section(section, window, cx);
            }));
            show_row(is_shown, None, cx).child(button)
        });
        let file = Button::new("open-settings-file")
            .ghost()
            .small()
            .icon(IconName::ExternalLink)
            .label(t!("settings.open_file").to_string())
            .tooltip(t!("settings.open_file_hint").to_string())
            .on_click(cx.listener(|page, _, _, cx| page.open_file(cx)));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(rems(LIST_REMS))
            .h_full()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .p_2()
                    .child(Input::new(&self.search).small().cleanable(true)),
            )
            .children(rows)
            .child(div().flex_1())
            .child(div().flex().p_2().child(file))
    }

    /// All settings with the searched word, whatever part they are in.
    fn show_found(&mut self, search: &str, cx: &mut Context<Self>) -> AnyElement {
        let parts = Section::ALL.into_iter().filter_map(|section| {
            let settings = section.settings().iter().copied();
            let found: Vec<Setting> = settings.filter(|setting| setting.has(search)).collect();
            (!found.is_empty()).then_some((section, found))
        });
        let show_part = |section: Section| {
            let title = div().pt_4().text_color(cx.theme().muted_foreground);
            div().flex().flex_col().child(title.child(section.title()))
        };
        let mut parts: Vec<Div> = parts
            .map(|(section, found)| {
                let rows = found.into_iter().map(|one| self.show_setting(one, cx));
                show_part(section).children(rows)
            })
            .collect();
        let keys = find_keys(search);
        if !keys.is_empty() {
            parts.push(show_part(Section::Keys).child(show_keys(keys, cx)));
        }
        if !parts.is_empty() {
            return show_scrolling(div().children(parts)).into_any_element();
        }
        // The word can be the name of a part, such as the notes.
        match Section::ALL.into_iter().find(|section| section.has(search)) {
            Some(section) => self.show_section(section, cx),
            None => {
                let nothing = div().pt_2().text_color(cx.theme().muted_foreground);
                show_scrolling(nothing.child(t!("settings.nothing_found").to_string()))
                    .into_any_element()
            }
        }
    }

    fn show_section(&mut self, section: Section, cx: &mut Context<Self>) -> AnyElement {
        let title = div()
            .px_4()
            .pt_4()
            .text_base()
            .font_weight(FontWeight::SEMIBOLD)
            .child(section.title());
        let settings = section.settings().iter();
        let settings: Vec<Div> = settings
            .filter_map(|&setting| self.can_choose(setting).then_some(setting))
            .map(|setting| self.show_setting(setting, cx))
            .collect();
        let page = div().flex().flex_col().size_full().child(title);
        match section {
            Section::General | Section::Agents => {
                page.child(show_scrolling(div().children(settings)))
            }
            Section::Trusted => page.child(show_scrolling(self.show_trusted(cx))),
            Section::Keys => {
                let clicks = div()
                    .pt_2()
                    .pb_3()
                    .whitespace_normal()
                    .text_color(cx.theme().muted_foreground)
                    .child(t!("keys.clicks").to_string());
                let keys = div().child(clicks).child(show_keys(all_keys(), cx));
                page.child(show_scrolling(keys))
            }
            Section::About => page.child(show_scrolling(self.show_about(cx))),
            Section::Notes => {
                let folder = &self.data_folder;
                let notes = self
                    .notes
                    .get_or_insert_with(|| cx.new(|cx| NoteList::new(folder, cx)));
                page.child(div().flex_1().min_h_0().child(notes.clone()))
            }
            Section::WebApps => {
                let folder = &self.data_folder;
                let apps = self.web_apps.get_or_insert_with(|| {
                    cx.new(|cx| WebAppList::new(folder, ListedApps::All, cx))
                });
                let settings = div().max_w(rems(WIDEST_REMS)).px_4().children(settings);
                page.child(settings)
                    .child(div().flex_1().min_h_0().child(apps.clone()))
            }
        }
        .into_any_element()
    }

    /// With one browser there is nothing to choose.
    fn can_choose(&self, setting: Setting) -> bool {
        let browsers = self.read.as_ref().map_or(0, |read| read.browsers.len());
        setting != Setting::Browser || browsers > 1
    }

    fn show_setting(&self, setting: Setting, cx: &Context<Self>) -> Div {
        let (control, problem) = match setting {
            Setting::Switch(switch) => (self.show_switch(switch, cx), None),
            Setting::Browser => (self.show_browsers(cx), None),
            Setting::Text(text) => {
                let field = self.fields.iter().find(|field| field.setting == text);
                let problem = field.and_then(|field| field.problem.clone());
                (field.map(show_field), problem)
            }
        };
        let theme = cx.theme();
        let hint = div()
            .text_color(theme.muted_foreground)
            .child(setting.hint());
        let problem = problem.map(|problem| div().text_color(theme.danger).child(problem));
        let text = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .whitespace_normal()
            .child(setting.title())
            .child(hint)
            .children(problem);
        div()
            .flex()
            .items_center()
            .gap_6()
            // As wide as the grids on the same page.
            .mx(rems(-0.5))
            .px_2()
            .py_3()
            .border_b_1()
            .border_color(line_color(cx))
            .child(text)
            .children(control)
    }

    /// Null until the settings are read.
    fn show_switch(&self, switch: Switch, cx: &Context<Self>) -> Option<Div> {
        let is_on = switch.is_on(&self.read.as_ref()?.settings);
        let page = cx.entity();
        let button = SwitchButton::new(switch.id())
            .small()
            .checked(is_on)
            .accessibility_label(Setting::Switch(switch).title())
            .on_change(move |&is_on, _, cx| {
                page.update(cx, |page, cx| page.turn(switch, is_on, cx));
            });
        Some(div().flex_none().child(button))
    }

    /// Null until the settings are read.
    fn show_browsers(&self, cx: &Context<Self>) -> Option<Div> {
        let read = self.read.as_ref()?;
        let chosen = &read.settings.rendering.web.first_browser;
        let any = t!("settings.any_browser").to_string();
        let page = cx.entity();
        let choice = show_browser_choice("", &read.browsers, chosen, any, move |browser, _, cx| {
            let browser = browser.clone();
            let change = move |file: &SettingsFile| {
                let saved = file.set_first_browser(&browser);
                saved.map_err(|error| error.text())
            };
            page.update(cx, |page, cx| page.change(change, |_, _| {}, cx));
        });
        Some(choice.flex_none())
    }

    /// The repositories whose files other programs may open.
    fn show_trusted(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let read = self.read.as_ref();
        let folders = read.map(|read| read.settings.rendering.trusted_repositories.as_slice());
        let hint = match folders {
            Some([]) => t!("settings.nothing_trusted"),
            _ => t!("settings.trusted_hint"),
        };
        let hint = div()
            .pt_2()
            .pb_3()
            .whitespace_normal()
            .text_color(theme.muted_foreground)
            .child(hint.to_string());
        let grid = Grid::new([
            (t!("grid.repository").to_string(), Width::Share(1.)),
            (String::new(), Width::Rems(9.)),
        ]);
        let rows = folders.unwrap_or_default().iter().enumerate();
        let rows = rows.map(|(number, folder)| {
            let repository = folder.clone();
            let take_back = Button::new(("take-back-trust", number))
                .outline()
                .small()
                .label(t!("settings.take_back").to_string())
                .on_click(cx.listener(move |page, _, _, cx| {
                    let repository = repository.clone();
                    let change = move |file: &SettingsFile| {
                        let saved = file.stop_trusting(&repository);
                        saved.map_err(|error| error.text())
                    };
                    page.change(change, |_, _| {}, cx);
                }));
            // In full, because two can differ only at the end.
            let path = div()
                .whitespace_normal()
                .child(folder.display().to_string());
            let take_back = div().flex().justify_end().child(take_back);
            show_grid_row(cx).child(grid.show_cells(0, [path, take_back], cx))
        });
        let rows: Vec<Div> = rows.collect();
        let rows =
            (!rows.is_empty()).then(|| show_grid().child(grid.show_heading(cx)).children(rows));
        div().flex().flex_col().child(hint).children(rows)
    }

    fn show_about(&self, cx: &Context<Self>) -> Div {
        let version = t!("settings.version", version = current_version()).to_string();
        let link = self.read.as_ref();
        let link = link.map(|read| fill_in_problem_link(&read.settings.problem_link));
        let tell = link.map(|link| {
            Button::new("tell-about-problem")
                .outline()
                .small()
                .icon(IconName::ExternalLink)
                .label(t!("settings.tell_about_problem").to_string())
                .on_click(move |_, _, cx| cx.open_url(&link))
        });
        let version = div().py_3().child(version);
        div()
            .child(version)
            .child(div().flex().children(tell))
            .text_color(cx.theme().foreground)
    }

    /// First the search, and then the page.
    fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.searched(cx).is_empty() {
            cx.emit(SettingsLeft);
            return;
        }
        self.choose_section(self.section, window, cx);
    }
}

fn show_field(field: &Field) -> Div {
    let width = if field.setting.is_number() {
        NUMBER_REMS
    } else {
        TEXT_REMS
    };
    let input = Input::new(&field.input)
        .id(field.setting.id())
        .small()
        .aria_label(Setting::Text(field.setting).title());
    div().flex_none().w(rems(width)).child(input)
}

fn show_scrolling(content: Div) -> impl IntoElement {
    div()
        .id("settings-rows")
        .flex_1()
        .min_h_0()
        .size_full()
        .overflow_y_scroll()
        .child(content.w_full().max_w(rems(WIDEST_REMS)).px_4().pb_4())
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fill_fields(window, cx);
        if take(&mut self.was_entered) {
            self.search
                .update(cx, |search, cx| search.focus(window, cx));
        }
        let search = self.searched(cx);
        let content = if search.is_empty() {
            self.show_section(self.section, cx)
        } else {
            self.show_found(&search, cx)
        };
        let problem = self.problem.clone().map(|problem| {
            let text = div().px_4().pt_4().whitespace_normal();
            text.text_color(cx.theme().danger).child(problem)
        });
        div()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|page, _: &LeaveSettings, window, cx| {
                page.step_back(window, cx);
            }))
            .flex()
            .size_full()
            .text_sm()
            .child(self.show_list(&search, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .when_some(problem, |content, problem| content.child(problem))
                    .child(div().flex_1().min_h_0().child(content)),
            )
    }
}
