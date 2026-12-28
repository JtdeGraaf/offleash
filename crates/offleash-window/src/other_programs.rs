//! Whether other programs may open the code of a review. The user says it once, for everything that opens it.

use std::path::{Path, PathBuf};

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::{
    App, ClickEvent, Context, Div, Entity, EventEmitter, ParentElement as _, SharedString,
    Styled as _, Window, div,
};
use offleash_core::settings::{RenderingSettings, SettingsFile};
use offleash_core::trust::{Trust, find_repository};
use rust_i18n::t;

use crate::background::BackgroundStore;
use crate::error_text::ErrorText as _;

pub struct OtherPrograms {
    pub settings: RenderingSettings,
    /// What the user said yes to, until the review closes.
    pub allowed: Option<Trust>,
    root: PathBuf,
    file: BackgroundStore<SettingsFile>,
}

pub enum OtherProgramsEvent {
    /// Whoever waited for a yes can go on.
    Allowed,
    /// With why.
    NotRemembered(String),
}

impl EventEmitter<OtherProgramsEvent> for OtherPrograms {}

impl OtherPrograms {
    /// `root` is the folder with the code.
    pub fn new(data_folder: &Path, root: PathBuf, settings: RenderingSettings, cx: &App) -> Self {
        let file = SettingsFile::in_folder(data_folder);
        Self {
            settings,
            allowed: None,
            root,
            file: BackgroundStore::new(file, cx),
        }
    }

    /// Only a guess. The core looks at who wrote the code.
    pub fn expects_yes(&self) -> bool {
        self.allowed.is_some() || !self.settings.trusted_repositories.is_empty()
    }

    fn allow(&mut self, trust: Trust, cx: &mut Context<Self>) {
        self.allowed = Some(trust);
        cx.emit(OtherProgramsEvent::Allowed);
    }

    fn trust_repository(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let saving = self.file.run(move |settings| {
            let repository = find_repository(&root).map_err(|error| error.text())?;
            let saved = settings.trust_repository(&repository);
            let saved = saved.and_then(|()| settings.read());
            saved.map_err(|error| error.text())
        });
        cx.spawn(async move |programs, cx| {
            let saved = saving.await;
            let _ = programs.update(cx, |programs, cx| match saved {
                Ok(settings) => {
                    programs.settings = settings.rendering;
                    cx.emit(OtherProgramsEvent::Allowed);
                }
                Err(reason) => cx.emit(OtherProgramsEvent::NotRemembered(reason)),
            });
        })
        .detach();
    }
}

/// What it means to say yes, and to what the user can say it. `id` tells the buttons apart, and `no` is what happens
/// without a yes.
pub fn show_choices(
    programs: &Entity<OtherPrograms>,
    id: &str,
    text: String,
    trust: Trust,
    no: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let asked = programs.clone();
    let only_now = Button::new(SharedString::from(format!("render once {id}")))
        .outline()
        .small()
        .label(t!("rendering.only_now").to_string())
        .on_click(move |_, _, cx| asked.update(cx, |programs, cx| programs.allow(trust, cx)));
    let always = (trust == Trust::NotGiven).then(|| {
        let asked = programs.clone();
        Button::new(SharedString::from(format!("render always {id}")))
            .outline()
            .small()
            .label(t!("rendering.always").to_string())
            .on_click(move |_, _, cx| asked.update(cx, OtherPrograms::trust_repository))
    });
    let no = Button::new(SharedString::from(format!("render never {id}")))
        .ghost()
        .small()
        .label(t!("rendering.no").to_string())
        .on_click(no);
    let choices = div().flex().gap_2().child(only_now).children(always);
    let choices = choices.child(no);
    let text = div().whitespace_normal().child(text);
    div().flex().flex_col().gap_2().child(text).child(choices)
}
