//! What a file looks like, in a picture that another program made of it.

use std::borrow::Cow;
use std::collections::HashMap;
use std::mem::replace;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    App, ClickEvent, Context, Div, Image, ImageFormat, ParentElement as _, Pixels, SharedString,
    Styled as _, Window, div, px,
};
use offleash_core::previews::{Picture, Rendered};
use offleash_core::rendering::{Answer, RenderingError, Renderings, find_renderer};
use offleash_core::trust::{Trust, find_repository};
use rust_i18n::t;

use crate::background::BackgroundStore;
use crate::error_text::ErrorText as _;
use crate::review::enlarging::LargePicture;
use crate::review::loaded::LoadedReview;
use crate::review::previews::{show_box, show_side};

/// The pictures of the files that were on screen, by path.
pub(super) struct RenderedFiles {
    files: HashMap<String, RenderedFile>,
    /// What the reader said yes to, until the review closes.
    pub(super) allowed: Option<Trust>,
    /// Makes one picture at a time, because each one starts a heavy program.
    renderings: BackgroundStore<Renderings>,
    /// Nobody needs the pictures that are still waiting when this is gone.
    is_open: Arc<()>,
}

struct RenderedFile {
    /// The change it was made for.
    patch: String,
    is_busy: bool,
    /// Null until the first answer.
    shown: Option<Shown>,
}

pub(super) struct Pictures {
    before: Option<Arc<Image>>,
    now: Option<Arc<Image>>,
    pub(super) looks_the_same: bool,
}

enum Shown {
    Pictures(Pictures),
    /// Whether the reader wants to know more before they decide.
    Question(Trust, bool),
    Problem(SharedString),
}

impl RenderedFiles {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            files: HashMap::new(),
            allowed: None,
            renderings: BackgroundStore::new(Renderings::default(), cx),
            is_open: Arc::new(()),
        }
    }

    /// Before and now, with a title. Empty when there are no pictures.
    pub(super) fn sides_of(&self, path: &str) -> Vec<(String, Arc<Image>)> {
        match self.files.get(path).and_then(|file| file.shown.as_ref()) {
            Some(Shown::Pictures(pictures)) => pictures.sides(),
            _ => Vec::new(),
        }
    }

    /// Pictures stay in memory until they are let go of.
    pub(super) fn forget_all(&mut self, cx: &mut App) {
        for (_, file) in self.files.drain() {
            file.shown.into_iter().for_each(|shown| shown.forget(cx));
        }
    }

    /// Copies of the files don't stay behind on the PC.
    pub(super) fn delete_copies(&mut self) -> impl Future<Output = ()> + use<> {
        // What is still waiting is not made any more.
        self.is_open = Arc::new(());
        self.renderings
            .run(|renderings| *renderings = Renderings::default())
    }
}

impl Shown {
    fn forget(self, cx: &mut App) {
        if let Self::Pictures(pictures) = self {
            pictures.forget(cx);
        }
    }
}

impl From<Rendered> for Pictures {
    fn from(rendered: Rendered) -> Self {
        let looks_the_same = rendered.looks_the_same();
        let as_image = |picture: Picture| {
            let image = Image::from_bytes(ImageFormat::Png, picture.content);
            Arc::new(image)
        };
        Self {
            looks_the_same,
            before: rendered.before.map(as_image),
            now: rendered.now.map(as_image),
        }
    }
}

impl Pictures {
    pub(super) fn forget(self, cx: &mut App) {
        for image in self.before.into_iter().chain(self.now) {
            image.remove_asset(cx);
        }
    }

    /// Next to each other, or only one when nothing changed.
    pub(super) fn show(&self, height: Pixels, cx: &App) -> Div {
        let sides = self.sides().into_iter();
        let sides = sides.map(|(title, image)| show_side(title, show_box(Some(image), cx), cx));
        div().flex().gap_4().w_full().h(height).children(sides)
    }

    /// With their titles.
    fn sides(&self) -> Vec<(String, Arc<Image>)> {
        let title = |title: Cow<str>, image: &Option<Arc<Image>>| {
            image.clone().map(|image| (title.into_owned(), image))
        };
        let sides = if self.looks_the_same {
            [None, title(t!("rendering.same"), &self.now)]
        } else {
            let before = title(t!("preview.before"), &self.before);
            [before, title(t!("preview.now"), &self.now)]
        };
        sides.into_iter().flatten().collect()
    }
}

impl LoadedReview {
    /// Null for a file that no program can make a picture of.
    pub(super) fn show_rendering(
        &mut self,
        path: &SharedString,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        self.render_again_after_change(path, cx);
        let settings = &self.live.settings.rendering;
        let (renderer, _) = find_renderer(path, settings)?;
        let expects_pictures =
            self.rendered.allowed.is_some() || !settings.trusted_repositories.is_empty();
        let (renderer, height) = (renderer.to_owned(), px(settings.shown_height as f32));
        let file = self.rendered.files.get(path.as_str())?;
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
            Some(Shown::Pictures(pictures)) => {
                let large = LargePicture::Rendering(path.clone());
                div().child(self.show_clickable(pictures.show(height, cx), large, cx))
            }
        };
        let again = if file.is_busy {
            let text = t!("rendering.busy", program = renderer).to_string();
            div().text_color(quiet).child(text)
        } else {
            let shown_path = path.clone();
            let again = Button::new(SharedString::from(format!("render {path}")))
                .link()
                .xsmall()
                .label(t!("rendering.again").to_string())
                .on_click(cx.listener(move |review, _, _, cx| review.render(&shown_path, cx)));
            div().flex().child(again)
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
                .on_click(
                    cx.listener(move |review, _, _, cx| review.open_question(&path, true, cx)),
                );
            return div().flex().child(ask);
        }
        let text = match trust {
            Trust::WorkOfOthers => t!("rendering.work_of_others", program = renderer),
            Trust::NotGiven | Trust::Given => t!("rendering.not_trusted", program = renderer),
        };
        let shown_path = path.clone();
        let no = cx.listener(move |review, _, _, cx| review.open_question(&shown_path, false, cx));
        self.show_choices(path, text.to_string(), trust, no, cx)
    }

    /// What it means to say yes, and to what the user can say it. `id` tells the buttons apart, and `no` is what happens
    /// without a yes.
    pub(super) fn show_choices(
        &self,
        id: &str,
        text: String,
        trust: Trust,
        no: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &Context<Self>,
    ) -> Div {
        let only_now = Button::new(SharedString::from(format!("render once {id}")))
            .outline()
            .small()
            .label(t!("rendering.only_now").to_string())
            .on_click(cx.listener(move |review, _, _, cx| review.allow(trust, cx)));
        let always = (trust == Trust::NotGiven).then(|| {
            Button::new(SharedString::from(format!("render always {id}")))
                .outline()
                .small()
                .label(t!("rendering.always").to_string())
                .on_click(cx.listener(|review, _, _, cx| review.trust_repository(cx)))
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

    fn open_question(&mut self, path: &str, opens: bool, cx: &mut Context<Self>) {
        let file = self.rendered.files.get_mut(path);
        if let Some(Shown::Question(_, is_open)) = file.and_then(|file| file.shown.as_mut()) {
            *is_open = opens;
            cx.notify();
        }
    }

    fn allow(&mut self, trust: Trust, cx: &mut Context<Self>) {
        self.rendered.allowed = Some(trust);
        self.make_pictures_after_yes(cx);
    }

    fn make_pictures_after_yes(&mut self, cx: &mut Context<Self>) {
        self.rendered.forget_all(cx);
        self.render_pages_after_yes(cx);
        cx.notify();
    }

    fn trust_repository(&mut self, cx: &mut Context<Self>) {
        let root = self.live.source.root.clone();
        let saving = self.settings.run(move |settings| {
            let repository = find_repository(&root).map_err(|error| error.text())?;
            let saved = settings.trust_repository(&repository);
            let saved = saved.and_then(|()| settings.read());
            saved.map_err(|error| error.text())
        });
        cx.spawn(async move |review, cx| {
            let saved = saving.await;
            let _ = review.update(cx, |review, cx| match saved {
                Ok(settings) => {
                    review.live.settings.rendering = settings.rendering;
                    review.make_pictures_after_yes(cx);
                }
                Err(reason) => {
                    let text = t!("review.not_remembered", reason = reason).to_string();
                    review.notify_about(text, cx);
                }
            });
        })
        .detach();
    }

    fn render_again_after_change(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(change) = self.live.find_change(path) else {
            return;
        };
        if find_renderer(path, &self.live.settings.rendering).is_none() {
            return;
        }
        let known = self.rendered.files.get(path);
        if known.is_none_or(|known| known.patch != change.patch) {
            self.render(path, cx);
        }
    }

    /// The last picture stays on screen until the next one is there.
    fn render(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(change) = self.live.find_change(path).cloned() else {
            return;
        };
        let shown = self.rendered.files.remove(path);
        let file = RenderedFile {
            patch: change.patch.clone(),
            is_busy: true,
            shown: shown.and_then(|file| file.shown),
        };
        self.rendered.files.insert(path.to_owned(), file);

        let (source, allowed) = (self.live.source.clone(), self.rendered.allowed);
        let settings = self.live.settings.rendering.clone();
        let (path, patch) = (path.to_owned(), change.patch.clone());
        let is_open = Arc::downgrade(&self.rendered.is_open);
        let rendering = self.rendered.renderings.run(move |renderings| {
            is_open.upgrade()?;
            let (code, data_folder) = (source.compared(), &source.data_folder);
            Some(renderings.render(code, data_folder, &change, &settings, allowed))
        });
        cx.spawn(async move |review, cx| {
            let Some(answer) = rendering.await else {
                return;
            };
            let _ = review.update(cx, |review, cx| {
                review.take_over_rendering(&path, &patch, answer, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn take_over_rendering(
        &mut self,
        path: &str,
        patch: &str,
        answer: Result<Answer, RenderingError>,
        cx: &mut Context<Self>,
    ) {
        let file = self.rendered.files.get_mut(path);
        // It can have changed again in the meantime.
        let Some(file) = file.filter(|file| file.patch == patch) else {
            return;
        };
        file.is_busy = false;
        let shown = match answer {
            Ok(Answer::Rendered(rendered)) => Some(Shown::Pictures(rendered.into())),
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
