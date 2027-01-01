//! A page of a web app that the user can use. It shows the pictures of a browser, and passes on what the user does.

mod asking;
mod pointer;
mod typing;

use std::future::Future;
use std::mem::take;
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender, unbounded};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, EventEmitter,
    FocusHandle, Focusable, Image, ImageFormat, InteractiveElement as _, IntoElement, KeyBinding,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NavigationDirection, NoAction,
    ObjectFit, ParentElement as _, Pixels, Point, Render, RenderImage, ScrollEvent, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, SvgRenderer, Task, Window,
    canvas, div, img, prelude::FluentBuilder as _, px,
};
use offleash_core::page_requests::ToldText;
use offleash_core::running::progress::Sides;
use offleash_core::spot::Spot;
use offleash_core::web_apps::elements::{Gesture, Place, Pointed, Target};
use offleash_core::web_apps::keys::Key;
use offleash_core::web_apps::live::{
    Answerer, Input, Listener, LiveEvent, LivePage, PageSize, Question, Reader,
};
use offleash_core::web_apps::shots::{Comparison, ComparisonTexts, Sharpness, Shot, ShotPart};
use rust_i18n::t;

use crate::background::BackgroundStore;
use crate::web_pages::live_page::asking::OpenList;
use crate::web_pages::live_page::pointer::{LetGo, Moves, Pointer};

const KEY_CONTEXT: &str = "LivePage";
/// While the user drags the edge of the window, the page would only fall behind.
const TIME_UNTIL_RESIZE: Duration = Duration::from_millis(100);
/// They mean something else in Offleash, but the page has to get them.
const KEYS_FOR_THE_PAGE: [&str; 21] = [
    "escape",
    "tab",
    "shift-tab",
    "ctrl-f",
    "alt-left",
    "alt-right",
    "f5",
    "ctrl-r",
    "ctrl-z",
    "f3",
    "shift-f3",
    "f4",
    "f7",
    "shift-f7",
    "f8",
    "alt-up",
    "alt-down",
    "alt-enter",
    "shift-alt-enter",
    "alt-c",
    "ctrl-,",
];

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(KEYS_FOR_THE_PAGE.map(|key| KeyBinding::new(key, NoAction {}, Some(KEY_CONTEXT))));
}

/// What comes from the browser, ready to show.
pub(super) enum News {
    Picture(Arc<RenderImage>),
    Address(String),
    NoAnswer,
    /// Why, as the browser says it.
    WhyNoAnswer(Option<String>),
    Loading(bool),
    Failed(String),
    CanGoBack(bool),
    Question(Question),
    Answered,
    Ended,
    /// What the page did with what the user did, in the same order.
    Did(Did),
    /// After a press of the mouse button, with the number of clicks.
    Pointed(Pointed, usize),
    Picked(Picked),
    /// Where the thing is that a click would pick.
    Outlined(Option<Place>),
    Copied(String),
    Cut(String),
    Resized(PageSize),
    /// Where the mouse of the other version is here. Null when what it is on is not surely here.
    Followed(Gesture, Option<Spot>),
    /// Whether what the user chose from a list in the other version is here too.
    Chosen(bool),
}

/// What the user did here, so the other version can do the same.
#[derive(Clone)]
pub(super) enum Did {
    /// On this thing. Null where there is nothing.
    Mouse(Gesture, Option<Target>),
    /// The mouse went away.
    Leave,
    Choose(Target, String),
    /// Anything but the mouse, because that depends on where things are.
    Send(Input),
    /// Whether it was a yes.
    Answer(bool),
    GoBack,
    Reload,
}

impl EventEmitter<Did> for ShownPage {}

/// The user wants to load the page again.
pub(super) struct NewCodeWanted;

impl EventEmitter<NewCodeWanted> for ShownPage {}

/// The user goes on in this version.
pub(super) struct Used;

impl EventEmitter<Used> for ShownPage {}

/// The page is there, also after it was loaded again.
pub(super) struct Loaded;

impl EventEmitter<Loaded> for ShownPage {}

/// Why the user picks something on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PickFor {
    Comment,
    Picture,
}

pub(super) enum Picked {
    /// The user changed their mind.
    Nothing,
    /// To write about it.
    Comment(String),
    /// To take a picture of it.
    Picture(Target),
}

impl EventEmitter<Picked> for ShownPage {}

pub(super) struct ShownPage {
    page: BackgroundStore<LivePage>,
    answerer: BackgroundStore<Answerer>,
    pub(super) reader: Reader,
    /// For what happens on the thread of the page.
    news: Sender<News>,
    choosing: Option<OpenList>,
    question: Option<Question>,
    /// The button went up while the page waited for an answer. The page hears of it after that.
    let_go: Option<LetGo>,
    /// The user pressed the mouse button here, and holds it.
    is_pressed: bool,
    /// The other version does what the user does here.
    pub(super) is_shared: bool,
    /// Null unless the user is in the other version.
    pointer: Option<Pointer>,
    /// Of the mouse here, and of the one of the other version.
    moves: Moves,
    followed: Moves,
    /// The last click in the other version was not done here. What the user types is not for this one then.
    pub(super) is_lost: bool,
    focus: FocusHandle,
    /// Null until the first one.
    picture: Option<Arc<RenderImage>>,
    pub(super) address: SharedString,
    pub(super) can_go_back: bool,
    /// The bar above the pages is about this version.
    pub(super) is_marked: bool,
    /// Not null when the next click is to pick something, so the page doesn't get it.
    pub(super) picks: Option<PickFor>,
    outline: Option<Place>,
    pub(super) has_ended: bool,
    is_loading: bool,
    /// Nobody answers at the address. What the browser says about it, which can be nothing.
    pub(super) no_answer: Option<SharedString>,
    /// The last error on the page.
    error: Option<SharedString>,
    size: PageSize,
    /// What the page was asked to be. The same as `size` soon after.
    wanted: PageSize,
    /// In pixels of the page. Null when it is as wide as the room there is for it.
    width: Option<usize>,
    resizing: Option<Task<()>>,
    /// Where it was drawn last.
    bounds: Bounds<Pixels>,
    /// What an agent read here last. Null before the first time.
    told_agent: Option<ToldText>,
}

pub(super) struct Channel {
    sender: Sender<News>,
    news: Receiver<News>,
}

/// The browser works on another thread, and so does reading its pictures.
pub(super) fn listen(svg_renderer: SvgRenderer) -> (Listener, Channel) {
    let (sender, news) = unbounded();
    let to_page = sender.clone();
    let listener = move |event| {
        let one = match event {
            LiveEvent::Picture(picture) => {
                let picture = Image::from_bytes(ImageFormat::Jpeg, picture);
                // The next one comes soon.
                let Ok(picture) = picture.to_image_data(svg_renderer.clone()) else {
                    return;
                };
                News::Picture(picture)
            }
            LiveEvent::Address(address) => News::Address(address),
            LiveEvent::NoAnswer => News::NoAnswer,
            LiveEvent::Loading(is_loading) => News::Loading(is_loading),
            LiveEvent::Failed(error) => News::Failed(error),
            LiveEvent::Question(question) => News::Question(question),
            LiveEvent::Answered => News::Answered,
            LiveEvent::Ended => News::Ended,
        };
        // The page can be closed by now.
        let _ = sender.try_send(one);
    };
    (
        Box::new(listener),
        Channel {
            sender: to_page,
            news,
        },
    )
}

impl ShownPage {
    pub(super) fn new(
        page: LivePage,
        channel: Channel,
        size: PageSize,
        cx: &mut Context<Self>,
    ) -> Self {
        let Channel { sender, news } = channel;
        cx.spawn(async move |shown, cx| {
            while let Ok(one) = news.recv().await {
                let is_open = shown.update(cx, |shown, cx| shown.take_over(one, cx));
                if is_open.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.on_release(|shown, cx| shown.forget_picture(cx)).detach();
        Self {
            answerer: BackgroundStore::new(page.answerer(), cx),
            reader: page.reader(),
            page: BackgroundStore::new(page, cx),
            news: sender,
            choosing: None,
            question: None,
            let_go: None,
            is_pressed: false,
            is_shared: false,
            pointer: None,
            moves: Moves::default(),
            followed: Moves::default(),
            is_lost: false,
            focus: cx.focus_handle(),
            picture: None,
            address: SharedString::default(),
            can_go_back: false,
            is_marked: false,
            picks: None,
            outline: None,
            has_ended: false,
            is_loading: false,
            no_answer: None,
            error: None,
            size,
            wanted: size,
            width: None,
            resizing: None,
            bounds: Bounds::default(),
            told_agent: None,
        }
    }

    fn take_over(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Picture(picture) => {
                self.forget_picture(cx);
                self.picture = Some(picture);
            }
            News::Address(address) => {
                self.address = address.into();
                self.no_answer = None;
                self.do_next(|page| Some(News::CanGoBack(page.can_go_back())));
            }
            News::Loading(is_loading) => {
                self.is_loading = is_loading;
                if is_loading {
                    self.error = None;
                } else {
                    cx.emit(Loaded);
                }
            }
            News::NoAnswer => {
                self.no_answer = Some(SharedString::default());
                self.do_next(|page| Some(News::WhyNoAnswer(page.why_no_answer())));
            }
            News::WhyNoAnswer(reason) => {
                // It can have an answer by now.
                if let (Some(known), Some(reason)) = (&mut self.no_answer, reason) {
                    *known = reason.into();
                }
            }
            News::Failed(error) => self.error = Some(error.into()),
            News::CanGoBack(can_go_back) => self.can_go_back = can_go_back,
            News::Question(question) => self.question = Some(question),
            News::Answered => {
                self.question = None;
                self.let_go_after_answer();
            }
            News::Ended => self.has_ended = true,
            News::Did(did) => cx.emit(did),
            News::Pointed(pointed, clicks) => match pointed.choices {
                Some(choices) => self.choosing = Some(OpenList::new(pointed.target, choices)),
                None => cx.emit(Did::Mouse(Gesture::Press(clicks), Some(pointed.target))),
            },
            News::Picked(picked) => cx.emit(picked),
            News::Outlined(place) => self.outline = place.filter(|_| self.picks.is_some()),
            News::Copied(text) if text.is_empty() => {}
            News::Copied(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            News::Cut(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                cx.emit(Did::Send(Input::Key(Key::new("delete"))));
            }
            News::Resized(size) => self.size = size,
            News::Followed(gesture, spot) => self.show_followed(gesture, spot),
            News::Chosen(is_here) => self.is_lost = !is_here,
        }
        cx.notify();
    }

    /// It stays in memory until it is let go of.
    fn forget_picture(&mut self, cx: &mut App) {
        if let Some(picture) = self.picture.take() {
            cx.drop_image(picture, None);
        }
    }

    /// To another page, in this version only.
    pub(super) fn go_to(&self, address: String) {
        if self.question.is_none() {
            // The page tells what went wrong.
            drop(self.page.run(move |page| page.go_to(&address)));
        }
    }

    /// Does it here, and tells the other version.
    pub(super) fn do_as_user(&mut self, did: Did, cx: &mut Context<Self>) {
        if self.question.is_some() {
            return;
        }
        // First the page needs the code as it is now.
        if matches!(did, Did::Reload) {
            cx.emit(NewCodeWanted);
            return;
        }
        self.follow(did.clone(), cx);
        cx.emit(did);
    }

    fn send(&self, input: Input) {
        if self.question.is_some() {
            return;
        }
        self.do_next(move |page| {
            page.send(&input);
            Some(News::Did(Did::Send(input)))
        });
    }

    /// Tells in the same order as it was asked.
    fn do_next(&self, work: impl FnOnce(&LivePage) -> Option<News> + Send + 'static) {
        let news = self.news.clone();
        let doing = self.page.run(move |page| {
            if let Some(one) = work(page) {
                // The page can be closed by now.
                let _ = news.try_send(one);
            }
        });
        drop(doing);
    }

    /// Does what the user did in the other version.
    pub(super) fn follow(&mut self, did: Did, cx: &mut Context<Self>) {
        match did {
            Did::Answer(is_yes) => self.answer(is_yes, cx),
            // The page would do it later, after the answer.
            Did::Mouse(gesture @ Gesture::Release(_), target) if self.question.is_some() => {
                self.let_go = Some(LetGo::There(gesture, target));
            }
            did if self.question.is_some() => {
                let is_lost = matches!(
                    did,
                    Did::Mouse(Gesture::Press(_), _) | Did::Choose(..) | Did::GoBack | Did::Reload
                );
                if is_lost {
                    self.is_lost = true;
                    drop(self.page.run(|page| page.lose(true)));
                }
                cx.notify();
            }
            Did::Mouse(gesture, target) => self.follow_mouse(gesture, target),
            Did::Leave => self.hide_pointer(cx),
            Did::Choose(target, text) => {
                self.do_next(move |page| {
                    let is_here = page.choose(&target, &text);
                    page.lose(!is_here);
                    Some(News::Chosen(is_here))
                });
            }
            // It can be the first page, or closed.
            Did::GoBack => drop(self.page.run(|page| page.go_back())),
            Did::Reload => drop(self.page.run(|page| page.reload())),
            Did::Send(input) => drop(self.page.run(move |page| page.follow_input(&input))),
        }
    }

    pub(super) fn pick(&mut self, picks: Option<PickFor>, cx: &mut Context<Self>) {
        self.picks = picks;
        self.outline = None;
        cx.notify();
    }

    pub(super) fn set_width(&mut self, width: Option<usize>, cx: &mut Context<Self>) {
        self.width = width;
        cx.notify();
    }

    /// The page always fills the place it is drawn in.
    fn fill(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        self.bounds = bounds;
        let wanted = size_for(bounds, self.width);
        if wanted == self.wanted {
            return;
        }
        self.wanted = wanted;
        self.resizing = Some(cx.spawn(async move |shown, cx| {
            cx.background_executor().timer(TIME_UNTIL_RESIZE).await;
            // The page can be closed by now.
            let _ = shown.update(cx, |shown, _| {
                shown.do_next(move |page| {
                    let resized = page.resize(wanted);
                    resized.is_ok().then_some(News::Resized(wanted))
                });
            });
        }));
    }

    /// Not while it waits for an answer, because the browser doesn't draw then.
    pub(super) fn can_take_shot(&self) -> bool {
        self.question.is_none() && !self.has_ended
    }

    pub(super) fn take_shot(
        &self,
        part: ShotPart,
        sharpness: Sharpness,
    ) -> impl Future<Output = Result<Option<Shot>, String>> + use<> {
        self.page.run(move |page| page.take_shot(&part, sharpness))
    }

    pub(super) fn compare_shots(
        &self,
        shots: Arc<Sides<Option<Shot>>>,
        how: Comparison,
        texts: ComparisonTexts,
    ) -> impl Future<Output = Result<Vec<u8>, String>> + use<> {
        self.page.run(move |page| {
            let (before, now) = (shots.before.as_ref(), shots.now.as_ref());
            page.compare_shots(before, now, &how, &texts)
        })
    }

    pub(super) fn page_width(&self) -> usize {
        self.size.width.round() as usize
    }

    /// The page is drawn smaller than it is when it is wider than its place.
    fn scale(&self) -> f32 {
        let width = f32::from(self.bounds.size.width).max(1.);
        self.size.width / width
    }

    fn spot(&self, position: Point<Pixels>) -> Spot {
        let inside = position - self.bounds.origin;
        let scale = self.scale();
        Spot {
            x: f32::from(inside.x) * scale,
            y: f32::from(inside.y) * scale,
        }
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        cx.emit(Used);
        cx.stop_propagation();
        if self.question.is_some() {
            return;
        }
        self.choosing = None;
        let (spot, clicks) = (self.spot(event.position), event.click_count);
        if let Some(reason) = self.picks {
            self.do_next(move |page| {
                Some(News::Picked(match reason {
                    PickFor::Comment => Picked::Comment(page.describe(spot)),
                    PickFor::Picture => page
                        .pick_at(spot)
                        .map_or(Picked::Nothing, |seen| Picked::Picture(seen.target)),
                }))
            });
            return;
        }
        self.is_lost = false;
        self.is_pressed = true;
        self.pointer = None;
        self.do_next(move |page| {
            let pointed = page.press(spot, clicks)?;
            Some(News::Pointed(pointed, clicks))
        });
    }

    /// Also outside of the page, after it was pressed inside.
    fn release(&mut self, event: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if take(&mut self.is_pressed) {
            self.use_mouse(
                Gesture::Release(event.click_count),
                self.spot(event.position),
            );
        }
    }

    fn move_to(&mut self, event: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        self.use_mouse(Gesture::Move(self.is_pressed), self.spot(event.position));
    }

    fn scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let (right, down) = (-f32::from(delta.x), -f32::from(delta.y));
        self.use_mouse(Gesture::Scroll(right, down), self.spot(event.position));
        cx.stop_propagation();
    }
}

fn size_for(bounds: Bounds<Pixels>, width: Option<usize>) -> PageSize {
    // Zero until it was drawn.
    let shown = bounds.size.map(|length| f32::from(length).max(1.));
    let width = width.map_or(shown.width, |width| width as f32);
    PageSize {
        width,
        height: shown.height * width / shown.width,
    }
}

impl ShownPage {
    /// What an empty page doesn't tell. An error matters more than waiting.
    fn show_state(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let (text, color) = match &self.error {
            Some(error) => (t!("pages.went_wrong", reason = error), cx.theme().warning),
            None if self.is_loading => (t!("pages.loading"), cx.theme().muted_foreground),
            None => return None,
        };
        let state = div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .px_2()
            .py_1()
            .bg(cx.theme().background)
            .text_color(color)
            .child(text.to_string());
        Some(state)
    }
}

impl Focusable for ShownPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ShownPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = cx.entity();
        let place = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                shown.update(cx, |shown, cx| shown.fill(bounds, cx));
                let focus = shown.read(cx).focus.clone();
                let input = ElementInputHandler::new(bounds, shown);
                window.handle_input(&focus, input, cx);
            },
        );
        let picture = self.picture.clone();
        let picture = picture.map(|picture| img(picture).size_full().object_fit(ObjectFit::Fill));
        let ended = self.has_ended.then(|| {
            div()
                .absolute()
                .inset_0()
                .p_4()
                .bg(cx.theme().background)
                .child(t!("pages.stopped").to_string())
        });
        div()
            .id("live page")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .when_some(self.width, |page, width| page.max_w(px(width as f32)))
            .border_1()
            .border_color(if self.is_marked {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .overflow_hidden()
            .when(self.picks.is_some(), |page| {
                page.cursor(CursorStyle::Crosshair)
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|shown, _, _, cx| {
                    shown.do_as_user(Did::GoBack, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(Self::move_to))
            .on_scroll(cx.listener(Self::scroll))
            .on_hover(cx.listener(|_, is_over: &bool, _, cx| {
                if !is_over {
                    cx.emit(Did::Leave);
                }
            }))
            .on_key_down(cx.listener(Self::press_key))
            .children(picture)
            .child(place.absolute().size_full().top(px(0.)).left(px(0.)))
            .children(self.show_outline(cx))
            .children(self.show_pointer(cx))
            .children(self.show_choices(cx))
            .children(self.show_state(cx))
            .children(self.show_no_answer(cx))
            .children(self.show_question(cx))
            .children(ended)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::*;

    #[test]
    fn a_page_fills_its_place_at_every_width() {
        let place = Bounds::new(Point::default(), size(px(640.), px(500.)));
        let size_at = |width| {
            let PageSize { width, height } = size_for(place, width);
            (width, height)
        };

        assert_eq!(size_at(None), (640., 500.));
        // It is drawn half as large, so there is more to see of it.
        assert_eq!(size_at(Some(1280)), (1280., 1000.));
    }
}
