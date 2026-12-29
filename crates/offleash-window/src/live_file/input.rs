//! Passes on what the user does with the mouse and the keys.

use std::mem::take;

use gpui_kit::{
    App, Bounds, Context, KeyBinding, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    ModifiersChangedEvent, MouseButton as Pressed, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    NoAction, Pixels, Point, ScrollEvent, Size, Window, point, px, size,
};
use offleash_core::comments::Side;
use offleash_core::live_programs::{Input, MouseButton};
use offleash_core::spot::Spot;

use crate::live_file::{LiveFileView, ShownVersion};

pub(super) const KEY_CONTEXT: &str = "LiveFile";

/// They mean something else in Offleash, but the program has to get them.
const KEYS_FOR_THE_PROGRAM: [&str; 16] = [
    "escape",
    "tab",
    "shift-tab",
    "f3",
    "shift-f3",
    "f4",
    "f7",
    "shift-f7",
    "f8",
    "ctrl-f",
    "ctrl-z",
    "alt-left",
    "alt-right",
    "alt-up",
    "alt-down",
    "alt-enter",
];

pub fn bind_keys(cx: &mut App) {
    let own = Some(KEY_CONTEXT);
    cx.bind_keys(KEYS_FOR_THE_PROGRAM.map(|key| KeyBinding::new(key, NoAction {}, own)));
}

/// What is down now.
#[derive(Default)]
pub(super) struct Held {
    keys: Vec<String>,
    modifiers: Modifiers,
    button: Option<MouseButton>,
}

impl LiveFileView {
    fn send(&mut self, input: Input) {
        if !self.is_paused {
            add_input(&mut self.inputs, input);
        }
    }

    fn send_key(&mut self, name: &str, text: Option<&str>, is_down: bool) {
        self.held.keys.retain(|key| key != name);
        if is_down {
            self.held.keys.push(name.to_owned());
        }
        self.send(Input::Key {
            name: name.to_owned(),
            text: text.unwrap_or_default().to_owned(),
            is_down,
        });
    }

    /// When the user goes elsewhere, the program doesn't hear any more that they let go.
    pub(super) fn let_go(&mut self) {
        for key in take(&mut self.held.keys) {
            self.send_key(&key, None, false);
        }
        self.held.modifiers = Modifiers::default();
        if let (Some(button), Some((_, at))) = (self.held.button.take(), self.pointer) {
            self.send(Input::Button {
                at,
                button,
                is_down: false,
            });
        }
    }

    pub(super) fn press_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_picking && event.keystroke.key == "escape" {
            self.pick(false, cx);
        }
        let Keystroke { key, key_char, .. } = &event.keystroke;
        self.send_key(key, key_char.as_deref(), true);
        cx.stop_propagation();
    }

    pub(super) fn release_key(
        &mut self,
        event: &KeyUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_key(&event.keystroke.key, None, false);
        cx.stop_propagation();
    }

    pub(super) fn change_modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        let before = self.held.modifiers;
        let now = event.modifiers;
        self.held.modifiers = now;
        for (name, was_down, is_down) in [
            ("shift", before.shift, now.shift),
            ("ctrl", before.control, now.control),
            ("alt", before.alt, now.alt),
        ] {
            if was_down != is_down {
                self.send_key(name, None, is_down);
            }
        }
    }

    /// Null before there is a picture.
    fn point(&mut self, side: Side, position: Point<Pixels>) -> Option<Spot> {
        let spot = self.version(side).spot_at(position)?;
        self.pointer = Some((side, spot));
        Some(spot)
    }

    pub(super) fn press(
        &mut self,
        side: Side,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(button), Some(at)) = (
            button_of(event.button),
            self.version(side).spot_at(event.position),
        ) else {
            return;
        };
        self.focus.focus(window, cx);
        cx.stop_propagation();
        cx.notify();
        self.pointer = Some((side, at));
        if take(&mut self.is_picking) {
            self.picked = Some((side, at));
            return;
        }
        self.held.button = Some(button);
        self.send(Input::Button {
            at,
            button,
            is_down: true,
        });
    }

    /// Also outside of the picture, after it was pressed inside.
    pub(super) fn release(&mut self, side: Side, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let button = button_of(event.button);
        if button.is_none() || self.held.button != button {
            return;
        }
        self.held.button = None;
        if let (Some(button), Some(at)) = (button, self.point(side, event.position)) {
            self.send(Input::Button {
                at,
                button,
                is_down: false,
            });
        }
        cx.notify();
    }

    pub(super) fn move_to(&mut self, side: Side, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some(to) = self.point(side, event.position) {
            self.send(Input::Move { to });
            cx.notify();
        }
    }

    pub(super) fn scroll(
        &mut self,
        side: Side,
        event: &ScrollEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let delta = event.delta.pixel_delta(window.line_height());
        let (right, down) = (-f32::from(delta.x), -f32::from(delta.y));
        if let Some(at) = self.point(side, event.position) {
            self.send(Input::Scroll { at, right, down });
        }
        cx.stop_propagation();
    }

    pub(super) fn is_button_down(&self) -> bool {
        self.held.button.is_some()
    }
}

/// Of moves in a row only the last one stays, because they come faster than steps.
fn add_input(inputs: &mut Vec<Input>, input: Input) {
    match (inputs.last_mut(), &input) {
        (Some(last @ Input::Move { .. }), Input::Move { .. }) => *last = input,
        _ => inputs.push(input),
    }
}

/// Null for the buttons to go back and forward, which are for Offleash.
fn button_of(pressed: Pressed) -> Option<MouseButton> {
    match pressed {
        Pressed::Left => Some(MouseButton::Left),
        Pressed::Right => Some(MouseButton::Right),
        Pressed::Middle => Some(MouseButton::Middle),
        Pressed::Navigate(_) => None,
    }
}

impl ShownVersion {
    /// Null before there is one.
    fn picture_size(&self) -> Option<Size<f32>> {
        let picture = self.picture.as_ref()?.size(0);
        let side = |pixels| i32::from(pixels) as f32;
        Some(size(side(picture.width), side(picture.height)))
    }

    /// In pixels of the picture.
    fn spot_at(&self, position: Point<Pixels>) -> Option<Spot> {
        let (origin, scale) = place_in(self.bounds, self.picture_size()?);
        let inside = position - origin;
        Some(Spot {
            x: f32::from(inside.x) / scale,
            y: f32::from(inside.y) / scale,
        })
    }

    /// From the top left of where it is drawn. Null next to the picture.
    pub(super) fn position_of(&self, spot: Spot) -> Option<Point<Pixels>> {
        let picture = self.picture_size()?;
        let (origin, scale) = place_in(self.bounds, picture);
        let is_inside =
            (0. ..picture.width).contains(&spot.x) && (0. ..picture.height).contains(&spot.y);
        let place = origin - self.bounds.origin;
        is_inside.then(|| place + point(px(spot.x * scale), px(spot.y * scale)))
    }
}

/// As large as fits, and in the middle. Gives the top left, and how many pixels of the screen one of its own is.
fn place_in(bounds: Bounds<Pixels>, picture: Size<f32>) -> (Point<Pixels>, f32) {
    let (width, height) = (
        f32::from(bounds.size.width).max(1.),
        f32::from(bounds.size.height).max(1.),
    );
    let scale = (width / picture.width).min(height / picture.height);
    let left = (width - picture.width * scale) / 2.;
    let top = (height - picture.height * scale) / 2.;
    (bounds.origin + point(px(left), px(top)), scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_stays_between_the_moves_around_it() {
        let to = |x| Input::Move {
            to: Spot { x, y: 0. },
        };
        let press = Input::Button {
            at: Spot { x: 2., y: 0. },
            button: MouseButton::Left,
            is_down: true,
        };
        let mut inputs = Vec::new();

        for input in [to(1.), to(2.), press.clone(), to(3.), to(4.)] {
            add_input(&mut inputs, input);
        }

        assert_eq!(inputs, [to(2.), press, to(4.)]);
    }

    #[test]
    fn a_picture_is_in_the_middle_of_its_place() {
        let bounds = Bounds::new(point(px(100.), px(50.)), size(px(640.), px(500.)));

        let wide = place_in(bounds, size(1280., 720.));
        let high = place_in(bounds, size(500., 1000.));

        assert_eq!(wide, (point(px(100.), px(120.)), 0.5));
        assert_eq!(high, (point(px(295.), px(50.)), 0.5));
    }
}
