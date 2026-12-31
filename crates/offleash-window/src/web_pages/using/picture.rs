//! One picture of both versions as they are now, to show to others.

use std::future::Future;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable as _, Image,
    ImageFormat, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    SharedString, Styled as _, Task, Window, assets, div, rems,
};
use offleash_core::comments::Side;
use offleash_core::page_requests::Versions;
use offleash_core::running::progress::Sides;
use offleash_core::settings::WebApp;
use offleash_core::web_apps::shots::{
    AgentPicture, Comparison, ComparisonKind, ComparisonTexts, Sharpness, Shot, ShotPart,
    pictures_folder, save_picture, save_picture_for_agent,
};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::side_by_side::show_large_box;
use crate::web_pages::WebPages;
use crate::web_pages::deployed::title_of;
use crate::web_pages::live_page::{PickFor, ShownPage};
use crate::web_pages::using::{OpenPages, UsedPages};

/// In the middle.
const FIRST_STRENGTH: f32 = 0.5;
const STRENGTH_STEP: f32 = 0.01;
const SLIDER_WIDTH_REMS: f32 = 10.;

pub(super) struct TakenPicture {
    part: ShotPart,
    kind: ComparisonKind,
    /// Of the line, or of the new version on top of the old one.
    strength: Entity<SliderState>,
    /// Null until they are there. They stay when only the way to show them changes.
    shots: Option<Arc<Sides<Option<Shot>>>>,
    /// A PNG. Null until it is there.
    picture: Option<Arc<Image>>,
    /// Such as that it was copied.
    told: Option<SharedString>,
    problem: Option<SharedString>,
    /// Null when there is nothing left to do.
    working: Option<Task<()>>,
    focus: FocusHandle,
}

impl OpenPages {
    /// A page with a question or without a browser gives no picture.
    pub(super) fn can_take_picture(&self, cx: &Context<WebPages>) -> bool {
        let mut pages = self.all();
        pages.all(|(_, page)| page.read(cx).can_take_shot())
    }

    pub(in crate::web_pages) fn forget_picture(&mut self, cx: &mut App) {
        let taken = self.picture.take();
        if let Some(picture) = taken.and_then(|taken| taken.picture) {
            picture.remove_asset(cx);
        }
    }
}

/// Others get the picture, so it has no addresses.
fn texts_for(app: &WebApp) -> ComparisonTexts {
    ComparisonTexts {
        before: title_of(app, Side::Old),
        now: title_of(app, Side::New),
        missing: t!("preview.not_here").to_string(),
    }
}

type TakenShot = Result<Option<Shot>, String>;

async fn take_all(
    shots: Vec<impl Future<Output = TakenShot>>,
) -> Result<Vec<Option<Shot>>, String> {
    let mut taken = Vec::new();
    for shot in shots {
        taken.push(shot.await?);
    }
    Ok(taken)
}

impl WebPages {
    /// What is on screen, unless the user chose something else before.
    pub fn take_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let part = match &self.used {
            Some(UsedPages::Open(open)) => open.picture.as_ref().map(|taken| taken.part.clone()),
            _ => return,
        };
        self.take_picture_of(part.unwrap_or(ShotPart::Visible), window, cx);
    }

    pub(super) fn take_picture_of(
        &mut self,
        part: ShotPart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sharpness) = self.sharpness(window, cx) else {
            return;
        };
        let Some(UsedPages::Open(open)) = &mut self.used else {
            return;
        };
        if !open.can_take_picture(cx) {
            return;
        }
        // First, so the versions are of the same moment.
        let take = |page: &Option<Entity<_>>| {
            let page = page.as_ref()?;
            Some(Self::take_shot(page, &part, sharpness, cx))
        };
        let (before, now) = (take(&open.sides.before), take(&open.sides.now));
        let last = open.picture.take();
        let (kind, strength, focus, picture) = match last {
            Some(last) => (last.kind, last.strength, last.focus, last.picture),
            None => {
                let strength = Self::make_slider(window, cx);
                (
                    ComparisonKind::SideBySide,
                    strength,
                    cx.focus_handle(),
                    None,
                )
            }
        };
        focus.focus(window, cx);
        let working = cx.spawn(async move |pages, cx| {
            let shots = async {
                let before = match before {
                    Some(before) => before.await?,
                    None => None,
                };
                let now = match now {
                    Some(now) => now.await?,
                    None => None,
                };
                Ok(Sides { before, now })
            };
            let shots: Result<_, String> = shots.await;
            // The review can be closed by now.
            let _ = pages.update(cx, |pages, cx| pages.take_over_shots(shots, sharpness, cx));
        });
        open.picture = Some(Box::new(TakenPicture {
            part,
            kind,
            strength,
            shots: None,
            picture,
            told: None,
            problem: None,
            working: Some(working),
            focus,
        }));
        cx.notify();
    }

    fn take_shot(
        page: &Entity<ShownPage>,
        part: &ShotPart,
        sharpness: Sharpness,
        cx: &Context<Self>,
    ) -> impl Future<Output = Result<Option<Shot>, String>> + use<> {
        page.read(cx).take_shot(part.clone(), sharpness)
    }

    /// Both versions beside each other or one of them, in files for an agent. The user keeps seeing the pages. Null when they
    /// can't give a picture now.
    pub(super) fn save_picture_of(
        &self,
        part: ShotPart,
        versions: Versions,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl Future<Output = Result<AgentPicture, String>> + use<>> {
        let sharpness = self.sharpness(window, cx)?;
        let Some(UsedPages::Open(open)) = &self.used else {
            return None;
        };
        if !open.can_take_picture(cx) {
            return None;
        }
        // One that is alone is not drawn again, so the smaller one has to come from the page too.
        let sizes = match versions {
            Versions::Both => vec![sharpness],
            Versions::Before | Versions::Now => vec![sharpness, sharpness.for_agent()],
        };
        let take = |page: &Option<Entity<_>>, is_wanted: bool| {
            let page = page.as_ref().filter(|_| is_wanted);
            let shots = page.into_iter().flat_map(|page| {
                let sizes = sizes.iter();
                sizes.map(|size| Self::take_shot(page, &part, *size, cx))
            });
            shots.collect::<Vec<_>>()
        };
        let before = take(&open.sides.before, versions != Versions::Now);
        let now = take(&open.sides.now, versions != Versions::Before);
        let drawer = open.marked_page()?.clone();
        let texts = texts_for(&open.app);
        let data_folder = self.source.data_folder.clone();
        let cx = cx.to_async();
        Some(async move {
            let (before, now) = (take_all(before).await?, take_all(now).await?);
            if before.iter().chain(&now).all(Option::is_none) {
                return Err(match part {
                    ShotPart::Named(name) => format!("there is no \"{name}\" on the page"),
                    _ => "this version has no such app".to_owned(),
                });
            }
            let (picture, seen) = if versions == Versions::Both {
                let first = |shots: Vec<Option<Shot>>| shots.into_iter().next().flatten();
                let shots = Arc::new(Sides {
                    before: first(before),
                    now: first(now),
                });
                let draw = |sharpness| {
                    let how = Comparison {
                        kind: ComparisonKind::SideBySide,
                        strength: FIRST_STRENGTH,
                        sharpness,
                    };
                    let (shots, texts) = (shots.clone(), texts.clone());
                    drawer.read_with(&cx, |page, _| page.compare_shots(shots, how, texts))
                };
                let (picture, seen) = (draw(sharpness), draw(sharpness.for_agent()));
                (picture.await?, seen.await?)
            } else {
                let mut shots = before.into_iter().chain(now).flatten();
                let mut next = || shots.next().ok_or("it gave no picture")?.to_png();
                (next()?, next()?)
            };
            let saving = run_in_background(&cx, move || {
                save_picture_for_agent(&data_folder, &picture, &seen, sharpness)
            });
            saving.await.map_err(|error| error.to_string())
        })
    }

    /// At least as sharp as the screen. Null when no page is open.
    fn sharpness(&self, window: &Window, cx: &Context<Self>) -> Option<Sharpness> {
        let web = &self.programs.read(cx).settings.web;
        matches!(self.used, Some(UsedPages::Open(_))).then(|| Sharpness {
            wanted: web.picture_sharpness.max(window.scale_factor()),
            longest_side: web.longest_picture_side as f32,
        })
    }

    fn make_slider(window: &Window, cx: &mut Context<Self>) -> Entity<SliderState> {
        let slider = SliderState::new().min(0.).max(1.).step(STRENGTH_STEP);
        let strength = cx.new(|_| slider.default_value(FIRST_STRENGTH));
        // Drawing takes too long to follow the mouse.
        cx.subscribe_in(&strength, window, |pages, _, event, window, cx| {
            if let SliderEvent::Release(_) = event {
                pages.draw_again(window, cx);
            }
        })
        .detach();
        strength
    }

    fn take_over_shots(
        &mut self,
        shots: Result<Sides<Option<Shot>>, String>,
        sharpness: Sharpness,
        cx: &mut Context<Self>,
    ) {
        let Some(UsedPages::Open(open)) = &mut self.used else {
            return;
        };
        let Some(taken) = &mut open.picture else {
            return;
        };
        match shots {
            Ok(shots) => {
                taken.shots = Some(Arc::new(shots));
                self.draw_picture(sharpness, cx);
            }
            Err(reason) => {
                taken.working = None;
                taken.problem = Some(t!("pages.no_picture", reason = reason).to_string().into());
            }
        }
        cx.notify();
    }

    fn draw_again(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(sharpness) = self.sharpness(window, cx) {
            self.draw_picture(sharpness, cx);
        }
    }

    fn draw_picture(&mut self, sharpness: Sharpness, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &mut self.used else {
            return;
        };
        let Some(page) = open.marked_page().cloned() else {
            return;
        };
        let Some(taken) = &mut open.picture else {
            return;
        };
        let Some(shots) = taken.shots.clone() else {
            return;
        };
        let how = Comparison {
            kind: taken.kind,
            strength: taken.strength.read(cx).value().end(),
            sharpness,
        };
        let drawing = page
            .read(cx)
            .compare_shots(shots, how, texts_for(&open.app));
        taken.working = Some(cx.spawn(async move |pages, cx| {
            let drawn = drawing.await;
            // The review can be closed by now.
            let _ = pages.update(cx, |pages, cx| pages.take_over_picture(drawn, cx));
        }));
        cx.notify();
    }

    fn take_over_picture(&mut self, drawn: Result<Vec<u8>, String>, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &mut self.used else {
            return;
        };
        let Some(taken) = &mut open.picture else {
            return;
        };
        taken.working = None;
        taken.told = None;
        match drawn {
            Ok(picture) => {
                let picture = Arc::new(Image::from_bytes(ImageFormat::Png, picture));
                if let Some(last) = taken.picture.replace(picture) {
                    last.remove_asset(cx);
                }
                taken.problem = None;
            }
            Err(reason) => {
                taken.problem = Some(t!("pages.no_picture", reason = reason).to_string().into());
            }
        }
        cx.notify();
    }

    pub(super) fn close_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(UsedPages::Open(open)) = &mut self.used {
            open.forget_picture(cx);
            if let Some(page) = open.marked_page() {
                page.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        }
    }

    fn tell_about_picture(
        &mut self,
        told: Result<SharedString, SharedString>,
        cx: &mut Context<Self>,
    ) {
        if let Some(UsedPages::Open(open)) = &mut self.used
            && let Some(taken) = &mut open.picture
        {
            taken.problem = told.as_ref().err().cloned();
            taken.told = told.ok();
            cx.notify();
        }
    }

    fn copy_picture(&mut self, picture: &Image, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_image(picture));
        self.tell_about_picture(Ok(t!("pages.picture_copied").to_string().into()), cx);
    }

    fn save_picture(picture: Arc<Image>, cx: &mut Context<Self>) {
        let name = t!("pages.picture_file").to_string();
        let chosen = cx.prompt_for_new_path(&pictures_folder(), Some(&name));
        cx.spawn(async move |pages, cx| {
            let saved = match chosen.await {
                Ok(Ok(Some(file))) => {
                    let to = file.display().to_string();
                    let saving =
                        run_in_background(cx, move || save_picture(&file, picture.bytes()));
                    match saving.await {
                        Ok(()) => Ok(t!("pages.picture_saved", file = to).to_string()),
                        Err(error) => Err(error.to_string()),
                    }
                }
                // Such as a Linux desktop without a window to choose files.
                Ok(Err(reason)) => Err(reason.to_string()),
                Ok(Ok(None)) | Err(_) => return,
            };
            let told = match saved {
                Ok(text) => Ok(text.into()),
                Err(reason) => Err(t!("pages.picture_not_saved", reason = reason)
                    .to_string()
                    .into()),
            };
            // The review can be closed by now.
            let _ = pages.update(cx, |pages, cx| pages.tell_about_picture(told, cx));
        })
        .detach();
    }

    /// In the place of the pages, until the user goes back to them.
    pub(super) fn show_picture(&self, taken: &TakenPicture, cx: &Context<Self>) -> Div {
        let picture = taken.picture.as_ref();
        let theme = cx.theme();
        let told = taken.told.clone().map(|told| div().child(told));
        let problem = taken.problem.clone();
        let problem = problem.map(|problem| {
            let problem = div().whitespace_normal().child(problem);
            problem.text_color(theme.danger)
        });
        let working = taken.working.is_some().then(|| {
            let working = div().text_color(theme.muted_foreground);
            working.child(t!("pages.taking_picture").to_string())
        });
        let use_picture = picture.map(|picture| show_uses(picture, cx));
        let bar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_4()
            .child(
                Button::new("close picture")
                    .ghost()
                    .small()
                    .icon(IconName::ChevronLeft)
                    .label(t!("pages.close_picture").to_string())
                    .on_click(cx.listener(|pages, _, window, cx| pages.close_picture(window, cx))),
            )
            .child(show_parts(&taken.part, cx))
            .child(show_kinds(taken.kind, cx))
            .children(show_strength(taken))
            .children(use_picture)
            .children(told)
            .children(working)
            .children(problem);
        let picture = picture.map(|picture| show_large_box(picture.clone(), cx));
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .track_focus(&taken.focus)
            .on_key_down(cx.listener(|pages, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    pages.close_picture(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(bar)
            .children(picture.map(|picture| picture.flex_1().min_h_0()))
    }

    fn choose_kind(&mut self, kind: ComparisonKind, window: &Window, cx: &mut Context<Self>) {
        if let Some(UsedPages::Open(open)) = &mut self.used
            && let Some(taken) = &mut open.picture
        {
            taken.kind = kind;
            self.draw_again(window, cx);
        }
    }

    /// The next click on a page is on the element to take a picture of.
    fn pick_element(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_picture(window, cx);
        self.pick(Some(PickFor::Picture), window, cx);
    }
}

/// Or back from choosing an element for it.
pub(super) fn show_way_to_picture(open: &OpenPages, cx: &Context<WebPages>) -> Button {
    if open.picks(cx) == Some(PickFor::Picture) {
        return Button::new("pick element")
            .ghost()
            .small()
            .icon(assets::IconName::Camera)
            .label(t!("pages.pick_element").to_string())
            .selected(true)
            .on_click(cx.listener(|pages, _, window, cx| pages.pick(None, window, cx)));
    }
    let text = t!("pages.take_picture").to_string();
    Button::new("take picture")
        .ghost()
        .small()
        .icon(assets::IconName::Camera)
        .tooltip(text.clone())
        .accessibility_label(text)
        .disabled(!open.can_take_picture(cx))
        .on_click(cx.listener(|pages, _, window, cx| pages.take_picture(window, cx)))
}

fn show_uses(picture: &Arc<Image>, cx: &Context<WebPages>) -> Div {
    let (to_copy, to_save) = (picture.clone(), picture.clone());
    let copy = Button::new("copy picture").primary().small();
    let copy = copy
        .label(t!("pages.copy_picture").to_string())
        .on_click(cx.listener(move |pages, _, _, cx| pages.copy_picture(&to_copy, cx)));
    let save = Button::new("save picture").outline().small();
    let save = save
        .label(t!("pages.save_picture").to_string())
        .on_click(cx.listener(move |_, _, _, cx| WebPages::save_picture(to_save.clone(), cx)));
    div().flex().gap_2().child(copy).child(save)
}

fn show_parts(part: &ShotPart, cx: &Context<WebPages>) -> ButtonGroup {
    let choices = [
        (
            "visible part",
            t!("pages.visible_part"),
            matches!(part, ShotPart::Visible),
        ),
        (
            "whole page",
            t!("pages.whole_page"),
            matches!(part, ShotPart::Whole),
        ),
        (
            "one element",
            t!("pages.one_element"),
            matches!(part, ShotPart::Element(_)),
        ),
    ];
    let buttons = choices
        .map(|(id, text, is_chosen)| Button::new(id).label(text.to_string()).selected(is_chosen));
    ButtonGroup::new("picture part")
        .outline()
        .xsmall()
        .children(buttons)
        .on_click(cx.listener(
            |pages, clicked: &Vec<usize>, window, cx| match clicked.first() {
                Some(0) => pages.take_picture_of(ShotPart::Visible, window, cx),
                Some(1) => pages.take_picture_of(ShotPart::Whole, window, cx),
                Some(_) => pages.pick_element(window, cx),
                None => {}
            },
        ))
}

fn show_kinds(kind: ComparisonKind, cx: &Context<WebPages>) -> ButtonGroup {
    let choices = [
        (
            "side by side",
            t!("pages.side_by_side"),
            ComparisonKind::SideBySide,
        ),
        ("stacked", t!("pages.stacked"), ComparisonKind::Stacked),
        ("slider", t!("pages.slider"), ComparisonKind::Slider),
        ("overlay", t!("pages.overlay"), ComparisonKind::Overlay),
        (
            "difference",
            t!("pages.difference"),
            ComparisonKind::Difference,
        ),
    ];
    let to_choose = choices.each_ref().map(|(_, _, choice)| *choice);
    let buttons = choices.map(|(id, text, choice)| {
        Button::new(id)
            .label(text.to_string())
            .selected(choice == kind)
    });
    ButtonGroup::new("picture kind")
        .outline()
        .xsmall()
        .children(buttons)
        .on_click(cx.listener(move |pages, clicked: &Vec<usize>, window, cx| {
            if let Some(choice) = clicked.first() {
                pages.choose_kind(to_choose[*choice], window, cx);
            }
        }))
}

/// Only where it does something.
fn show_strength(taken: &TakenPicture) -> Option<impl IntoElement + use<>> {
    let slider = Slider::new(&taken.strength).accessibility_label(t!("pages.strength").to_string());
    let slider = div().w(rems(SLIDER_WIDTH_REMS)).child(slider);
    taken.kind.has_strength().then_some(slider)
}
