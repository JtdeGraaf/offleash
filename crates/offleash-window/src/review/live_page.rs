//! A page of a web app that the user can use. It shows the pictures of a browser, and passes on what the user does.

use std::mem::take;
use std::sync::Arc;

use async_channel::{Receiver, unbounded};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Bounds, Context, FocusHandle, Focusable, Image, ImageFormat, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    ParentElement as _, Pixels, Point, Render, RenderImage, ScrollEvent, SharedString, Styled as _,
    StyledImage as _, SvgRenderer, Window, canvas, div, img, px,
};
use offleash_core::rendering::web::live::{Input, Listener, LiveEvent, LivePage, Spot};
use rust_i18n::t;

use crate::background::BackgroundStore;

/// What comes from the browser, ready to show.
pub(super) enum News {
    Picture(Arc<RenderImage>),
    Address(String),
    Ended,
}

pub(super) struct ShownPage {
    page: BackgroundStore<LivePage>,
    /// The user pressed the mouse button here, and holds it.
    is_pressed: bool,
    focus: FocusHandle,
    /// Null until the first one.
    picture: Option<Arc<RenderImage>>,
    pub(super) address: SharedString,
    has_ended: bool,
    /// Width and height, in its own pixels.
    size: (usize, usize),
    /// Where it was drawn last.
    bounds: Bounds<Pixels>,
}

/// The browser works on another thread, and so does reading its pictures.
pub(super) fn listen(svg_renderer: SvgRenderer) -> (Listener, Receiver<News>) {
    let (sender, news) = unbounded();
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
            // The next step shows them.
            LiveEvent::Question(_) | LiveEvent::Answered => return,
            LiveEvent::Ended => News::Ended,
        };
        // The page can be closed by now.
        let _ = sender.try_send(one);
    };
    (Box::new(listener), news)
}

impl ShownPage {
    pub(super) fn new(
        page: LivePage,
        news: Receiver<News>,
        size: (usize, usize),
        cx: &mut Context<Self>,
    ) -> Self {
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
            page: BackgroundStore::new(page, cx),
            is_pressed: false,
            focus: cx.focus_handle(),
            picture: None,
            address: SharedString::default(),
            has_ended: false,
            size,
            bounds: Bounds::default(),
        }
    }

    fn take_over(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Picture(picture) => {
                self.forget_picture(cx);
                self.picture = Some(picture);
            }
            News::Address(address) => self.address = address.into(),
            News::Ended => self.has_ended = true,
        }
        cx.notify();
    }

    /// It stays in memory until it is let go of.
    fn forget_picture(&mut self, cx: &mut App) {
        if let Some(picture) = self.picture.take() {
            cx.drop_image(picture, None);
        }
    }

    pub(super) fn go_back(&self) {
        // It can be the first page, or closed.
        drop(self.page.run(|page| page.go_back()));
    }

    fn send(&self, input: Input) {
        drop(self.page.run(move |page| page.send(&input)));
    }

    /// The page is drawn smaller or larger than it is.
    fn scale(&self) -> f32 {
        let width = f32::from(self.bounds.size.width).max(1.);
        self.size.0 as f32 / width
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
        cx.stop_propagation();
        self.is_pressed = true;
        self.send(Input::Press(self.spot(event.position), event.click_count));
    }

    /// Also outside of the page, after it was pressed inside.
    fn release(&mut self, event: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if take(&mut self.is_pressed) {
            self.send(Input::Release(self.spot(event.position), event.click_count));
        }
    }

    fn move_to(&mut self, event: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        self.send(Input::Move(self.spot(event.position), self.is_pressed));
    }

    fn scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let (right, down) = (-f32::from(delta.x), -f32::from(delta.y));
        self.send(Input::Scroll(self.spot(event.position), right, down));
        cx.stop_propagation();
    }
}

impl Focusable for ShownPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ShownPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ratio = self.size.0 as f32 / self.size.1 as f32;
        let shown = cx.entity();
        let place = canvas(
            |_, _, _| (),
            move |bounds, (), _, cx| {
                shown.update(cx, |shown, _| shown.bounds = bounds);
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
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .aspect_ratio(ratio)
            .border_1()
            .border_color(cx.theme().border)
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_move(cx.listener(Self::move_to))
            .on_scroll(cx.listener(Self::scroll))
            .children(picture)
            .child(place.absolute().size_full().top(px(0.)).left(px(0.)))
            .children(ended)
    }
}
