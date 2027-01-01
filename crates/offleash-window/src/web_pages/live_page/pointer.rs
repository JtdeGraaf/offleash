//! The second pointer: what the mouse does in the other version, on the same thing in this one.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{Context, Div, ParentElement as _, Styled as _, assets, div, px};
use offleash_core::comments::Side;
use offleash_core::page_requests::{SeenPage, ToldText};
use offleash_core::settings::WebApp;
use offleash_core::spot::Spot;
use offleash_core::web_apps::acting::Action;
use offleash_core::web_apps::deployed::DeployedCommit;
use offleash_core::web_apps::elements::{Gesture, Target};
use offleash_core::web_apps::live::Input;
use offleash_core::web_apps::looking::{Looked, Looking};

use crate::side_by_side::{RING_OPACITY, show_ring};
use crate::web_pages::live_page::{Did, News, ShownPage};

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

/// Where the button went up.
pub(super) enum LetGo {
    Here(Gesture, Spot),
    /// In the other version.
    There(Gesture, Option<Target>),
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
            if matches!(gesture, Gesture::Release(_)) {
                self.let_go = Some(LetGo::Here(gesture, spot));
            }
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

    pub(super) fn let_go_after_answer(&mut self) {
        match self.let_go.take() {
            Some(LetGo::Here(gesture, spot)) => self.use_mouse(gesture, spot),
            Some(LetGo::There(gesture, target)) => self.follow_mouse(gesture, target),
            None => {}
        }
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
    pub(in crate::web_pages) fn look(
        &self,
        looking: Looking,
    ) -> Option<impl Future<Output = Option<Looked>> + use<>> {
        let can_read = self.question.is_none() && !self.has_ended;
        can_read.then(|| self.page.run(move |page| page.look(&looking)))
    }

    /// `deployed` is as in `SeenPage`, and `looked` is null when nothing could be read. With `only_changes`, the agent gets
    /// what is new since the last time.
    pub(in crate::web_pages) fn describe_for_agent(
        &mut self,
        app: &WebApp,
        side: Side,
        deployed: Option<DeployedCommit>,
        looking: Looking,
        looked: Option<Looked>,
        only_changes: bool,
    ) -> SeenPage {
        let address = app.page_at(side, &self.address).to_owned();
        let (read, not_ready) = match looked {
            Some(Looked { read, not_ready }) => (Some(read), not_ready),
            None => (None, None),
        };
        let text = read.map(|read| {
            let told = ToldText {
                address: address.clone(),
                within: looking.within,
                lists_elements: looking.lists_elements,
                read,
            };
            let last = self.told_agent.take().filter(|_| only_changes);
            let text = told.since(last.as_ref());
            self.told_agent = Some(told);
            text
        });
        SeenPage {
            address,
            text,
            not_ready,
            error: self.error.as_ref().map(ToString::to_string),
            question: self.question.as_ref().map(|one| one.text.clone()),
            deployed,
            deployed_name: app.deployed_name(side).map(ToOwned::to_owned),
            has_no_answer: self.no_answer.is_some(),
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
        // A line above the page tells when a click was not done here.
        let pointer = self.pointer.filter(|pointer| !pointer.is_lost)?;
        let color = cx.theme().primary;
        let scale = self.scale();
        let spot = pointer.spot?;
        let opacity = if pointer.is_down {
            PRESSED_OPACITY
        } else {
            RING_OPACITY
        };
        let ring = show_ring(color, opacity);
        let arrow = Icon::new(assets::IconName::MousePointer2).small();
        Some(
            div()
                .absolute()
                .left(px(spot.x / scale))
                .top(px(spot.y / scale))
                .child(ring)
                .child(arrow.text_color(cx.theme().background)),
        )
    }
}
