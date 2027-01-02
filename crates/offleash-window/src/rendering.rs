//! What a file looks like, in a picture that another program made of it.

use std::collections::HashMap;
use std::mem::replace;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter, Image,
    ParentElement as _, SharedString, Styled as _, div, px,
};
use offleash_core::changes::FileChange;
use offleash_core::look::Source;
use offleash_core::rendering::{
    Answer, RenderedFile as RenderedSides, RenderingError, Renderings, find_renderer,
};
use offleash_core::trust::Trust;
use rust_i18n::t;

use crate::background::BackgroundStore;
use crate::error_text::ErrorText as _;
use crate::live_file::{LiveFileView, ToTry};
use crate::other_programs::{OtherPrograms, OtherProgramsEvent, show_choices};
use crate::side_by_side::{Pictures, show_clickable};
use crate::used_versions::tell_versions;

/// The pictures of the files that were on screen, by path.
pub struct RenderedFiles {
    source: Source,
    programs: Entity<OtherPrograms>,
    files: HashMap<String, RenderedFile>,
    /// Makes one picture at a time, because each one starts a heavy program.
    renderings: BackgroundStore<Renderings>,
    /// Nobody needs the pictures that are still waiting when this is gone.
    is_open: Arc<()>,
}

/// The user clicked on the pictures of the file with this path.
pub struct Enlarged(pub SharedString);

impl EventEmitter<Enlarged> for RenderedFiles {}

/// The user wants to try both versions of a file.
pub struct Tried(pub Entity<LiveFileView>);

impl EventEmitter<Tried> for RenderedFiles {}

struct RenderedFile {
    /// The change it was made for.
    patch: String,
    is_busy: bool,
    /// Null until the first answer.
    shown: Option<Shown>,
}

enum Shown {
    /// With a line for each side that needs one, such as about the version of the program.
    Pictures(Pictures, Vec<String>),
    /// Whether the reader wants to know more before they decide.
    Question(Trust, bool),
    Problem(SharedString),
}

impl RenderedFiles {
    pub fn new(source: Source, programs: Entity<OtherPrograms>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&programs, |files, _, event, cx| {
            if matches!(event, OtherProgramsEvent::Allowed) {
                files.forget_all(cx);
                cx.notify();
            }
        })
        .detach();
        cx.on_release(Self::forget_all).detach();
        cx.on_app_quit(|files, _| files.delete_copies()).detach();
        Self {
            source,
            programs,
            files: HashMap::new(),
            renderings: BackgroundStore::new(Renderings::default(), cx),
            is_open: Arc::new(()),
        }
    }

    /// Whether a program is set that can show how it looks.
    pub fn can_show(&self, path: &str, cx: &App) -> bool {
        find_renderer(path, &self.programs.read(cx).settings).is_some()
    }

    /// Before and now, with a title. Empty when there are no pictures.
    pub fn sides_of(&self, path: &str) -> Vec<(String, Arc<Image>)> {
        match self.files.get(path).and_then(|file| file.shown.as_ref()) {
            Some(Shown::Pictures(pictures, _)) => pictures.sides(),
            _ => Vec::new(),
        }
    }

    /// Pictures stay in memory until they are let go of.
    fn forget_all(&mut self, cx: &mut App) {
        for (_, file) in self.files.drain() {
            file.shown.into_iter().for_each(|shown| shown.forget(cx));
        }
    }

    /// Copies of the files don't stay behind on the PC.
    fn delete_copies(&mut self) -> impl Future<Output = ()> + use<> {
        // What is still waiting is not made any more.
        self.is_open = Arc::new(());
        self.renderings
            .run(|renderings| *renderings = Renderings::default())
    }
}

impl Shown {
    fn forget(self, cx: &mut App) {
        if let Self::Pictures(pictures, _) = self {
            pictures.forget(cx);
        }
    }
}

impl RenderedFiles {
    /// Null for a file that no program can make a picture of.
    pub fn show(&mut self, change: &FileChange, cx: &mut Context<Self>) -> Option<Div> {
        self.render_again_after_change(change, cx);
        let path = &SharedString::from(&change.path);
        let programs = self.programs.read(cx);
        let settings = &programs.settings;
        let (renderer, own_settings) = find_renderer(path, settings)?;
        let can_try = own_settings.live.is_some();
        let expects_pictures = programs.expects_yes();
        let (renderer, height) = (renderer.to_owned(), px(settings.shown_height as f32));
        let file = self.files.get(path.as_str())?;
        let quiet = cx.theme().muted_foreground;
        let shown = match &file.shown {
            // It can still be that the reader has to decide first.
            None if !expects_pictures => return None,
            None => div().h(height),
            Some(Shown::Question(trust, is_open)) => {
                return Some(self.show_question(path, &renderer, *trust, *is_open, cx));
            }
            Some(Shown::Problem(reason)) => {
                div().text_color(cx.theme().danger).child(reason.clone())
            }
            Some(Shown::Pictures(pictures, versions)) => {
                let (id, clicked) = (format!("rendering {path}"), path.clone());
                let enlarge = cx.listener(move |_, _: &ClickEvent, _, cx| {
                    cx.emit(Enlarged(clicked.clone()));
                });
                let versions = versions.iter().cloned();
                let versions = versions.map(|line| div().text_color(quiet).child(line));
                div()
                    .child(show_clickable(&id, pictures.show(height, cx), enlarge))
                    .children(versions)
            }
        };
        let again = if file.is_busy {
            let text = t!("rendering.busy", program = renderer).to_string();
            div().text_color(quiet).child(text)
        } else {
            let shown = change.clone();
            let tried = can_try.then(|| self.show_way_to_try(change, cx));
            let again = Button::new(SharedString::from(format!("render {path}")))
                .link()
                .xsmall()
                .label(t!("rendering.again").to_string())
                .on_click(cx.listener(move |files, _, _, cx| files.render(&shown, cx)));
            div().flex().gap_3().child(again).children(tried)
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(shown.w_full())
                .child(again),
        )
    }

    fn show_way_to_try(&self, change: &FileChange, cx: &Context<Self>) -> Button {
        let change = change.clone();
        Button::new(SharedString::from(format!("try {}", change.path)))
            .link()
            .xsmall()
            .label(t!("live_file.try").to_string())
            .on_click(cx.listener(move |files, _, _, cx| {
                let (source, programs) = (files.source.clone(), files.programs.clone());
                let change = change.clone();
                let view =
                    cx.new(|cx| LiveFileView::new(source, programs, ToTry::File(change), cx));
                cx.emit(Tried(view));
            }))
    }

    /// First only a quiet link. What it means comes when the reader is interested.
    fn show_question(
        &self,
        path: &SharedString,
        renderer: &str,
        trust: Trust,
        is_open: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if !is_open {
            let path = path.clone();
            let ask = Button::new(SharedString::from(format!("render {path}")))
                .link()
                .xsmall()
                .label(t!("rendering.ask").to_string())
                .on_click(cx.listener(move |files, _, _, cx| files.open_question(&path, true, cx)));
            return div().flex().child(ask);
        }
        let text = match trust {
            Trust::WorkOfOthers => t!("rendering.work_of_others", program = renderer),
            Trust::NotGiven | Trust::Given => t!("rendering.not_trusted", program = renderer),
        };
        let shown_path = path.clone();
        let no = cx.listener(move |files, _, _, cx| files.open_question(&shown_path, false, cx));
        show_choices(&self.programs, path, text.to_string(), trust, no)
    }

    fn open_question(&mut self, path: &str, opens: bool, cx: &mut Context<Self>) {
        let file = self.files.get_mut(path);
        if let Some(Shown::Question(_, is_open)) = file.and_then(|file| file.shown.as_mut()) {
            *is_open = opens;
            cx.notify();
        }
    }

    fn render_again_after_change(&mut self, change: &FileChange, cx: &mut Context<Self>) {
        if find_renderer(&change.path, &self.programs.read(cx).settings).is_none() {
            return;
        }
        let known = self.files.get(&change.path);
        if known.is_none_or(|known| known.patch != change.patch) {
            self.render(change, cx);
        }
    }

    /// The last picture stays on screen until the next one is there.
    fn render(&mut self, change: &FileChange, cx: &mut Context<Self>) {
        let shown = self.files.remove(&change.path);
        let file = RenderedFile {
            patch: change.patch.clone(),
            is_busy: true,
            shown: shown.and_then(|file| file.shown),
        };
        self.files.insert(change.path.clone(), file);

        let programs = self.programs.read(cx);
        let (settings, allowed) = (programs.settings.clone(), programs.allowed);
        let source = self.source.clone();
        let change = change.clone();
        let (path, patch) = (change.path.clone(), change.patch.clone());
        let is_open = Arc::downgrade(&self.is_open);
        let rendering = self.renderings.run(move |renderings| {
            is_open.upgrade()?;
            let (code, data_folder) = (source.compared(), &source.data_folder);
            Some(renderings.render(code, data_folder, &change, &settings, allowed))
        });
        cx.spawn(async move |files, cx| {
            let Some(answer) = rendering.await else {
                return;
            };
            // The review can be closed by now.
            let _ = files.update(cx, |files, cx| {
                files.take_over(&path, &patch, answer, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn take_over(
        &mut self,
        path: &str,
        patch: &str,
        answer: Result<Answer, RenderingError>,
        cx: &mut Context<Self>,
    ) {
        let file = self.files.get_mut(path);
        // It can have changed again in the meantime.
        let Some(file) = file.filter(|file| file.patch == patch) else {
            return;
        };
        file.is_busy = false;
        let shown = match answer {
            Ok(Answer::Rendered(rendered)) => {
                let RenderedSides {
                    pictures,
                    versions,
                    problems,
                } = *rendered;
                let versions = tell_versions(&versions);
                let line = |title, version: Option<String>, problem: Option<RenderingError>| {
                    let text = problem.map(|problem| problem.text()).or(version)?;
                    Some(format!("{title}: {text}"))
                };
                let before = line(t!("preview.before"), versions.before, problems.before);
                let now = line(t!("preview.now"), versions.now, problems.now);
                let lines = before.into_iter().chain(now).collect();
                Some(Shown::Pictures(pictures.into(), lines))
            }
            Ok(Answer::NeedsTrust(trust)) => Some(Shown::Question(trust, false)),
            Ok(Answer::NoRenderer) => None,
            Err(error) => Some(Shown::Problem(error.text().into())),
        };
        if let Some(earlier) = replace(&mut file.shown, shown) {
            earlier.forget(cx);
        }
        cx.notify();
    }
}
