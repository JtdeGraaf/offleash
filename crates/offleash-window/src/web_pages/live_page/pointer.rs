//! The second pointer: what the mouse does in the other version, on the same thing in this one.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{Context, Div, ParentElement as _, Styled as _, assets, div, px};
use offleash_core::page_requests::SeenPage;
use offleash_core::settings::WebApp;
use offleash_core::spot::Spot;
use offleash_core::web_apps::acting::Action;
use offleash_core::web_apps::elements::{Gesture, Target};
use offleash_core::web_apps::live::Input;
use rust_i18n::t;

use crate::web_pages::live_page::{Did, News, ShownPage};

/// Around the tip, in pixels of the screen. It stands out on light and dark pages.
const RING: f32 = 30.;
const RING_OPACITY: f32 = 0.25;
const OUTLINE_OPACITY: f32 = 0.15;
const PRESSED_OPACITY: f32 = 0.6;

/// Where the mouse of the other version would be in this one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Pointer {
    /// Null before it was anywhere.
    spot: Option<Spot>,
    is_down: bool,
    /// What the mouse is on in the other version is not surely here.
    is_lost: bool,
}

/// Moves come faster than a page can tell what is there, so only the last one counts.
#[derive(Clone, Default)]
pub(super) struct Moves(Arc<AtomicUsize>);

impl Moves {
    /// Tells later whether another one came.
    fn count(&self) -> impl FnOnce() -> bool + use<> {
        let mine = self.0.fetch_add(1, Ordering::Relaxed) + 1;
        let last = self.0.clone();
        move || last.load(Ordering::Relaxed) == mine
    }
}

fn input_for(gesture: Gesture, spot: Spot) -> Input {
    match gesture {
        Gesture::Move(is_down) => Input::Move(spot, is_down),
        Gesture::Press(clicks) => Input::Press(spot, clicks),
        Gesture::Release(clicks) => Input::Release(spot, clicks),
        Gesture::Scroll(right, down) => Input::Scroll(spot, right, down),
    }
}

impl ShownPage {
    /// What the mouse does here, for this version and the other one. A press has its own way, because it can open a list.
    pub(super) fn use_mouse(&mut self, gesture: Gesture, spot: Spot) {
        if self.question.is_some() {
            return;
        }
        self.pointer = None;
        if self.picks.is_some() {
            // The page stays as it is until something is picked.
            if matches!(gesture, Gesture::Move(_)) {
                self.outline_at(spot);
            }
            return;
        }
        let input = input_for(gesture, spot);
        if !self.is_shared {
            drop(self.page.run(move |page| page.send(&input)));
            return;
        }
        let is_last = matches!(gesture, Gesture::Move(_)).then(|| self.moves.count());
        self.do_next(move |page| {
            // First, because the page can change right after it.
            let target = is_last
                .is_none_or(|is_last| is_last())
                .then(|| page.point_at(spot));
            page.send(&input);
            Some(News::Did(Did::Mouse(gesture, target?)))
        });
    }

    fn outline_at(&self, spot: Spot) {
        let is_last = self.moves.count();
        self.do_next(move |page| {
            is_last().then(|| News::Outlined(page.pick_at(spot).map(|seen| seen.place)))
        });
    }

    /// Around what a click would pick.
    pub(super) fn show_outline(&self, cx: &Context<Self>) -> Option<Div> {
        let place = self.outline?;
        let scale = self.scale();
        let color = cx.theme().primary;
        let outline = div()
            .absolute()
            .left(px(place.x / scale))
            .top(px(place.y / scale))
            .w(px(place.width / scale))
            .h(px(place.height / scale));
        Some(
            outline
                .border_2()
                .border_color(color)
                .bg(color.opacity(OUTLINE_OPACITY)),
        )
    }

    /// The mouse went away from the other version.
    pub(in crate::web_pages) fn hide_pointer(&mut self, cx: &mut Context<Self>) {
        if self.pointer.take().is_some() {
            cx.notify();
        }
    }

    /// What an agent does here. The user sees where.
    pub(in crate::web_pages) fn act(
        &self,
        action: Action,
    ) -> impl Future<Output = Result<(), String>> + use<> {
        let is_waiting = self.question.is_some();
        let news = self.news.clone();
        self.page.run(move |page| {
            if is_waiting {
                return Err("the page waits until the user answers its question".to_owned());
            }
            if let Some((gesture, spot)) = page.act(&action)? {
                // The page can be closed by now.
                let _ = news.try_send(News::Followed(gesture, Some(spot)));
            }
            Ok(())
        })
    }

    /// Null while the page waits for an answer of the user, because nothing can be read then.
    pub(in crate::web_pages) fn read_text(
        &self,
        most_letters: usize,
    ) -> Option<impl Future<Output = String> + use<>> {
        let can_read = self.question.is_none() && !self.has_ended;
        can_read.then(|| self.page.run(move |page| page.read_text(most_letters)))
    }

    pub(in crate::web_pages) fn describe_for_agent(&self, app: &WebApp, text: String) -> SeenPage {
        SeenPage {
            address: app.page_at(&self.address).to_owned(),
            text,
            error: self.error.as_ref().map(ToString::to_string),
            question: self.question.as_ref().map(|one| one.text.clone()),
        }
    }

    pub(super) fn follow_mouse(&mut self, gesture: Gesture, target: Option<Target>) {
        // In between, a drag has places that matter.
        let is_last = matches!(gesture, Gesture::Move(false)).then(|| self.followed.count());
        self.do_next(move |page| {
            if is_last.is_some_and(|is_last| !is_last()) {
                return None;
            }
            let spot = page.follow(gesture, target.as_ref());
            Some(News::Followed(gesture, spot))
        });
    }

    pub(super) fn show_followed(&mut self, gesture: Gesture, spot: Option<Spot>) {
        let last = self.pointer;
        let was_lost = last.is_some_and(|pointer| pointer.is_lost);
        // There is nothing to let go of after a press that was not done.
        let is_after_lost = self.is_lost && matches!(gesture, Gesture::Release(_));
        self.pointer = Some(Pointer {
            spot: spot.or(last.and_then(|pointer| pointer.spot)),
            is_down: spot.is_some() && matches!(gesture, Gesture::Press(_) | Gesture::Move(true)),
            is_lost: spot.is_none() && (!is_after_lost || was_lost),
        });
        if matches!(gesture, Gesture::Press(_)) {
            self.is_lost = spot.is_none();
        }
    }

    pub(super) fn show_pointer(&self, cx: &Context<Self>) -> Option<Div> {
        let pointer = self.pointer?;
        let theme = cx.theme();
        let color = if pointer.is_lost {
            theme.warning
        } else {
            theme.primary
        };
        let scale = self.scale();
        let place = |spot: Spot| (px(spot.x / scale), px(spot.y / scale));
        let (left, top) = pointer.spot.map_or((px(0.), px(0.)), place);
        let opacity = if pointer.is_down {
            PRESSED_OPACITY
        } else {
            RING_OPACITY
        };
        let ring = div()
            .absolute()
            .left(px(-RING / 2.))
            .top(px(-RING / 2.))
            .size(px(RING))
            .rounded_full()
            .border_2()
            .border_color(color)
            .bg(color.opacity(opacity));
        let lost = pointer.is_lost.then(|| {
            div()
                .absolute()
                .left_4()
                .top_4()
                .px_2()
                .rounded(theme.radius)
                .bg(theme.background)
                .border_1()
                .border_color(color)
                .text_color(color)
                .whitespace_nowrap()
                .child(t!("pages.no_match").to_string())
        });
        let arrow = Icon::new(assets::IconName::MousePointer2).small();
        Some(
            div()
                .absolute()
                .left(left)
                .top(top)
                .child(ring)
                .child(arrow.text_color(theme.background))
                .children(lost),
        )
    }
}
