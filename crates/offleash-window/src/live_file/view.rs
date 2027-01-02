//! How both versions of a file look while the user tries them.

use std::mem::take;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _};
use gpui_kit::{
    AnyElement, Context, CursorStyle, Div, InteractiveElement as _, IntoElement, MouseButton,
    ObjectFit, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Window, assets, canvas, div, img, prelude::FluentBuilder as _,
    px, rems,
};
use offleash_core::comments::Side;
use offleash_core::trust::Trust;
use rust_i18n::t;

use crate::live_file::input::KEY_CONTEXT;
use crate::live_file::{Closed, LiveFileView, State, ToTry};
use crate::other_programs::show_choices;
use crate::side_by_side::{RING_OPACITY, show_ring, show_sides};

const PRESSED_OPACITY: f32 = 0.6;
const STOPPED_OPACITY: f32 = 0.5;
const LOG_HEIGHT_REMS: f32 = 12.;

impl LiveFileView {
    fn show_bar(&self, window: &Window, cx: &Context<Self>) -> Div {
        let pause = if self.is_paused {
            t!("live_file.go_on")
        } else {
            t!("live_file.pause")
        };
        let is_paused = self.is_paused;
        let pause = Button::new("pause").small().label(pause.to_string());
        let pause = if is_paused {
            pause.primary()
        } else {
            pause.outline()
        };
        let pause = match &self.to_try {
            ToTry::File(_) => pause,
            ToTry::Program(_) => pause.tooltip(t!("desktop_programs.pause_hint").to_string()),
        };
        let pause = pause.on_click(cx.listener(move |view, _, _, cx| view.pause(!is_paused, cx)));
        let text = if self.has_code_changed {
            t!("live_file.changed")
        } else {
            t!("live_file.again")
        };
        let again = Button::new("start again").small();
        let again = if self.has_code_changed {
            again.primary()
        } else {
            again.ghost()
        };
        let again = again
            .icon(assets::IconName::RotateCw)
            .label(text.to_string())
            .tooltip(t!("live_file.again_with").to_string())
            .on_click(cx.listener(|view, _, _, cx| view.open(cx)));
        let is_picking = self.is_picking;
        let comment = if is_picking {
            t!("preview.pick")
        } else {
            t!("preview.comment")
        };
        let comment = Button::new("comment on what is there")
            .ghost()
            .small()
            .icon(assets::IconName::MessageSquareText)
            .label(comment.to_string())
            .selected(is_picking)
            .on_click(cx.listener(move |view, _, _, cx| view.pick(!is_picking, cx)));
        let has_logs = self.reading_logs.is_some();
        let logs = Button::new("show logs")
            .ghost()
            .small()
            .label(t!("live_file.log").to_string())
            .selected(has_logs)
            .on_click(cx.listener(move |view, _, _, cx| {
                view.wants_focus = true;
                view.show_logs(!has_logs, cx);
            }));
        let choose = cx.listener(|view, only: &Option<Side>, _, cx| view.show_only(*only, cx));
        let keys = if self.takes_keys(window) {
            t!("live_file.has_keys")
        } else {
            t!("live_file.click_for_keys")
        };
        let goes_on = self.before.is_running() || self.now.is_running();
        let keys = (goes_on && !is_paused).then(|| {
            let quiet = div().text_color(cx.theme().muted_foreground);
            quiet.child(keys.to_string())
        });
        let bar = div().flex().flex_wrap().flex_none().items_center().gap_2();
        bar.child(show_sides(self.only, choose))
            .child(pause)
            .child(again)
            .child(comment)
            .child(logs)
            .children(keys)
    }

    fn show_version(&self, side: Side, window: &Window, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let version = self.version(side);
        let title = match side {
            Side::Old => t!("preview.before"),
            Side::New => t!("preview.now"),
        };
        let title = match &version.made_with {
            Some(made_with) => format!("{title}, {made_with}"),
            None => title.to_string(),
        };
        let title = if self.is_paused {
            t!("live_file.paused", version = title).to_string()
        } else {
            title
        };
        let stopped = version.why_stopped.as_ref().map(|reason| {
            // One that had a window can also be closed by the user.
            let (text, color) = if version.picture.is_some() {
                (t!("live_file.stopped"), theme.foreground)
            } else {
                (t!("live_file.not_started"), theme.danger)
            };
            let quiet = div().text_color(theme.muted_foreground);
            div()
                .whitespace_normal()
                .child(div().text_color(color).child(text.to_string()))
                .child(quiet.child(reason.clone()))
        });
        let log = version.log.as_ref().map(|log| {
            div()
                .id(name_of(side, "log"))
                .flex_none()
                .h(rems(LOG_HEIGHT_REMS))
                .p_2()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .bg(theme.sidebar)
                .font_family(theme.mono_font_family.clone())
                .text_xs()
                .overflow_y_scroll()
                .track_scroll(&version.log_scroll)
                .whitespace_normal()
                .child(log.clone())
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_1()
            .child(div().text_color(theme.muted_foreground).child(title))
            .children(stopped)
            .children(
                version
                    .has_place()
                    .then(|| self.show_picture(side, window, cx)),
            )
            .children(log)
    }

    fn show_picture(&self, side: Side, window: &Window, cx: &Context<Self>) -> AnyElement {
        let version = self.version(side);
        let picture = version.picture.clone();
        let is_missing = picture.is_none();
        let has_stopped = version.why_stopped.is_some();
        let edge = if self.takes_keys(window) {
            cx.theme().ring
        } else {
            cx.theme().border
        };
        // Both versions send their first picture together.
        let has_other = self.before.picture.is_some() || self.now.picture.is_some();
        let missing = (is_missing && has_other).then(|| {
            let text = t!("preview.not_here").to_string();
            div().p_2().child(text)
        });
        let view = cx.entity();
        let place = canvas(
            |_, _, _| (),
            move |bounds, (), _, cx| {
                view.update(cx, |view, _| view.version_mut(side).bounds = bounds);
            },
        );
        // Exactly as large as its place, or a wide one would be cut off below.
        let picture = picture.map(|picture| {
            let picture = img(picture).absolute().inset_0().size_full();
            let picture = picture.object_fit(ObjectFit::Contain);
            picture.when(has_stopped, |picture| picture.opacity(STOPPED_OPACITY))
        });
        div()
            .id(name_of(side, "picture"))
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(edge)
            .bg(cx.theme().sidebar)
            .when(self.is_picking, |shown| {
                shown.cursor(CursorStyle::Crosshair)
            })
            .on_any_mouse_down(cx.listener(move |view, event, window, cx| {
                view.press(side, event, window, cx);
            }))
            .map(|shown| {
                let buttons = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];
                buttons.into_iter().fold(shown, |shown, button| {
                    shown
                        .on_mouse_up(
                            button,
                            cx.listener(move |view, event, _, cx| view.release(side, event, cx)),
                        )
                        .on_mouse_up_out(
                            button,
                            cx.listener(move |view, event, _, cx| {
                                // Else the other version would hear it as well.
                                if view.pointer.is_some_and(|(at, _)| at == side) {
                                    view.release(side, event, cx);
                                }
                            }),
                        )
                })
            })
            .on_mouse_move(cx.listener(move |view, event, _, cx| view.move_to(side, event, cx)))
            .on_scroll(cx.listener(move |view, event, window, cx| {
                view.scroll(side, event, window, cx);
            }))
            .on_hover(cx.listener(|view, is_over: &bool, _, cx| {
                if !is_over && !view.is_button_down() {
                    view.pointer = None;
                    cx.notify();
                }
            }))
            .children(picture)
            .child(place.absolute().size_full().top(px(0.)).left(px(0.)))
            .children(missing)
            .children(self.show_pointer(side, cx))
            .into_any_element()
    }

    /// Where the mouse is in the other version.
    fn show_pointer(&self, side: Side, cx: &Context<Self>) -> Option<Div> {
        // Nothing happens there while they stand still.
        let pointer = self.pointer.filter(|_| !self.is_paused);
        let (_, spot) = pointer.filter(|(at, _)| *at != side)?;
        let position = self.version(side).position_of(spot)?;
        let opacity = if self.is_button_down() {
            PRESSED_OPACITY
        } else {
            RING_OPACITY
        };
        let ring = show_ring(cx.theme().primary, opacity);
        let place = div().absolute().left(position.x).top(position.y);
        Some(place.child(ring))
    }

    fn show_question(&self, trust: Trust, cx: &Context<Self>) -> Div {
        let text = match (&self.to_try, trust) {
            (ToTry::File(_), Trust::WorkOfOthers) => t!("live_file.work_of_others"),
            (ToTry::File(_), Trust::NotGiven | Trust::Given) => t!("live_file.not_trusted"),
            (ToTry::Program(program), Trust::WorkOfOthers) => {
                t!("desktop_programs.work_of_others", program = program.name)
            }
            (ToTry::Program(program), Trust::NotGiven | Trust::Given) => {
                t!("desktop_programs.not_trusted", program = program.name)
            }
        };
        let no = cx.listener(|_, _, _, cx| cx.emit(Closed));
        show_choices(&self.programs, "try", text.to_string(), trust, no)
    }
}

fn name_of(side: Side, part: &str) -> SharedString {
    let version = match side {
        Side::Old => "before",
        Side::New => "now",
    };
    format!("live {part} {version}").into()
}

impl Render for LiveFileView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.steps_unseen = 0;
        self.screen_scale = window.scale_factor();
        if take(&mut self.wants_focus) {
            self.focus.focus(window, cx);
        }
        if !(self.focus.is_focused(window) && window.is_window_active()) {
            self.let_go();
        }
        if let Some(text) = self.wants_comment.take() {
            cx.defer_in(window, move |view, window, cx| {
                (view.on_comment)(text, window, cx);
            });
        }
        let all = div().flex().flex_col().size_full().gap_2();
        match &self.state {
            State::Opening { following, .. } => all
                .child(match &self.to_try {
                    ToTry::File(_) => t!("live_file.opening").to_string(),
                    ToTry::Program(_) => t!("desktop_programs.opening").to_string(),
                })
                .child(following.clone())
                .into_any_element(),
            State::Question(trust) => all.child(self.show_question(*trust, cx)).into_any_element(),
            State::Problem(reason) => all
                .child(div().text_color(cx.theme().danger).child(reason.clone()))
                .child(
                    div().flex().child(
                        Button::new("try again")
                            .outline()
                            .small()
                            .label(t!("live_file.try_again").to_string())
                            .on_click(cx.listener(|view, _, _, cx| view.open(cx))),
                    ),
                )
                .into_any_element(),
            State::Open { .. } => {
                let shown = [Side::Old, Side::New].into_iter();
                let shown = shown.filter(|side| self.only.is_none_or(|only| only == *side));
                let shown: Vec<Div> = shown
                    .map(|side| self.show_version(side, window, cx))
                    .collect();
                let view = cx.entity();
                let place = canvas(
                    |_, _, _| (),
                    move |bounds, (), _, cx| view.update(cx, |view, _| view.place = bounds),
                );
                let sides = div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_4()
                    .when(self.is_stacked(cx), |sides| sides.flex_col().gap_2())
                    .child(place.absolute().size_full().top(px(0.)).left(px(0.)))
                    .children(shown);
                all.when(self.takes_keys(window), |all| all.key_context(KEY_CONTEXT))
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::press_key))
                    .on_key_up(cx.listener(Self::release_key))
                    .on_modifiers_changed(cx.listener(Self::change_modifiers))
                    .child(self.show_bar(window, cx))
                    .child(sides)
                    .into_any_element()
            }
        }
    }
}
