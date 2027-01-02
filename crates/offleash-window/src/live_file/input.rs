//! Passes on what the user does with the mouse and the keys.

use std::mem::take;

use gpui_kit::{
    App, Bounds, Context, KeyBinding, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    ModifiersChangedEvent, MouseButton as Pressed, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    NoAction, Pixels, Point, ScrollEvent, Size, Window, point, px, size,
};
use offleash_core::comments::Side;
use offleash_core::live_programs::{Input, MouseButton};
use offleash_core::settings::SmallestWindow;
use offleash_core::spot::Spot;

use crate::live_file::{LiveFileView, ShownVersion, ToTry};

pub(super) const KEY_CONTEXT: &str = "LiveFile";

/// They mean something else in Offleash, but the program has to get them.
const KEYS_FOR_THE_PROGRAM: [&str; 23] = [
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
    "shift-alt-enter",
    "alt-c",
    "ctrl-w",
    "ctrl-shift-f",
    "ctrl-shift-s",
    "ctrl-shift-t",
    "ctrl-,",
];

/// With Shift, a key gets the name of what it types then. The program has to hear about the key itself.
const WITH_SHIFT: [(&str, &str); 21] = [
    ("!", "1"),
    ("@", "2"),
    ("#", "3"),
    ("$", "4"),
    ("%", "5"),
    ("^", "6"),
    ("&", "7"),
    ("*", "8"),
    ("(", "9"),
    (")", "0"),
    ("_", "-"),
    ("+", "="),
    ("{", "["),
    ("}", "]"),
    ("|", "\\"),
    (":", ";"),
    ("\"", "'"),
    ("<", ","),
    (">", "."),
    ("?", "/"),
    ("~", "`"),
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
    buttons: Vec<MouseButton>,
}

/// Windows then doesn't say that Shift is down, also when it is.
fn is_symbol(key: &str) -> bool {
    let mut letters = key.chars();
    let only = letters.next().filter(|_| letters.next().is_none());
    only.is_some_and(|letter| !letter.is_alphanumeric())
}

fn name_of_key(pressed: &Keystroke, has_shift: bool) -> &str {
    let mut known = WITH_SHIFT.iter();
    let known = known.find(|(typed, _)| has_shift && *typed == pressed.key);
    known.map_or(&pressed.key, |(_, name)| name)
}

impl LiveFileView {
    /// Otherwise they do what they always do in Offleash, such as going to the next button.
    pub(super) fn takes_keys(&self, window: &Window) -> bool {
        let goes_on = self.before.is_running() || self.now.is_running();
        self.focus.is_focused(window) && (goes_on && !self.is_paused || self.is_picking)
    }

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

    fn name_for_it(&self, pressed: &Keystroke) -> String {
        match &self.to_try {
            // Windows knows which key types a symbol, on every keyboard.
            ToTry::Program(_) => pressed.key.clone(),
            ToTry::File(_) => name_of_key(pressed, self.held.modifiers.shift).to_owned(),
        }
    }

    /// When the user goes elsewhere, the program doesn't hear any more that they let go.
    pub(super) fn let_go(&mut self) {
        for key in take(&mut self.held.keys) {
            self.send_key(&key, None, false);
        }
        self.held.modifiers = Modifiers::default();
        let buttons = take(&mut self.held.buttons);
        if let Some((_, at)) = self.pointer {
            for button in buttons {
                self.send(Input::Button {
                    at,
                    button,
                    is_down: false,
                    clicks: 1,
                });
            }
        }
    }

    pub(super) fn press_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.takes_keys(window) {
            return;
        }
        if event.keystroke.key == "escape" && event.keystroke.modifiers.shift {
            self.let_go();
            window.focus_next(cx);
            cx.stop_propagation();
            return cx.notify();
        }
        if self.is_picking && event.keystroke.key == "escape" {
            self.pick(false, cx);
        }
        let pressed = &event.keystroke;
        // They can be down since before this had the focus.
        let mut modifiers = pressed.modifiers;
        modifiers.shift |= self.held.modifiers.shift && is_symbol(&pressed.key);
        self.hold_modifiers(modifiers);
        let name = self.name_for_it(pressed);
        self.send_key(&name, pressed.key_char.as_deref(), true);
        cx.stop_propagation();
    }

    pub(super) fn release_key(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.takes_keys(window) {
            return;
        }
        let name = self.name_for_it(&event.keystroke);
        self.send_key(&name, None, false);
        cx.stop_propagation();
    }

    pub(super) fn change_modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        self.hold_modifiers(event.modifiers);
    }

    fn hold_modifiers(&mut self, now: Modifiers) {
        let before = self.held.modifiers;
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
        if self.is_picking && self.version(side).why_stopped.is_some() {
            // It can't tell any more what is there.
            self.is_picking = false;
            self.wants_comment = Some(self.start_of_comment(side, None));
            cx.stop_propagation();
            return cx.notify();
        }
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
        self.held.buttons.push(button);
        self.send(Input::Button {
            at,
            button,
            is_down: true,
            clicks: event.click_count,
        });
    }

    /// Also outside of the picture, after it was pressed inside.
    pub(super) fn release(&mut self, side: Side, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(button) = button_of(event.button) else {
            return;
        };
        if !self.held.buttons.contains(&button) {
            return;
        }
        self.held.buttons.retain(|held| *held != button);
        if let Some(at) = self.point(side, event.position) {
            self.send(Input::Button {
                at,
                button,
                is_down: false,
                clicks: event.click_count,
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
        !self.held.buttons.is_empty()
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

/// As large as its place, or the same shape and larger when that is too small to use. In pixels of the screen. Null before
/// there is a place.
pub(super) fn size_of_window(
    place: Size<Pixels>,
    smallest: SmallestWindow,
    screen_scale: f32,
) -> Option<(u32, u32)> {
    let (width, height) = (f32::from(place.width), f32::from(place.height));
    if width < 1. || height < 1. {
        return None;
    }
    let larger = (f32::from(smallest.width) / width).max(f32::from(smallest.height) / height);
    let scale = larger.max(1.) * screen_scale;
    Some((
        (width * scale).round() as u32,
        (height * scale).round() as u32,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_fills_its_place_but_stays_large_enough_to_use() {
        let smallest = SmallestWindow {
            width: 900,
            height: 600,
        };
        let size_in =
            |width, height, scale| size_of_window(size(px(width), px(height)), smallest, scale);

        assert_eq!(size_in(1000., 800., 1.), Some((1000, 800)));
        assert_eq!(size_in(1000., 800., 1.5), Some((1500, 1200)));
        assert_eq!(size_in(450., 600., 1.), Some((900, 1200)));
        assert_eq!(size_in(0., 0., 1.), None);
    }

    #[test]
    fn a_click_stays_between_the_moves_around_it() {
        let to = |x| Input::Move {
            to: Spot { x, y: 0. },
        };
        let press = Input::Button {
            at: Spot { x: 2., y: 0. },
            button: MouseButton::Left,
            is_down: true,
            clicks: 1,
        };
        let mut inputs = Vec::new();

        for input in [to(1.), to(2.), press.clone(), to(3.), to(4.)] {
            add_input(&mut inputs, input);
        }

        assert_eq!(inputs, [to(2.), press, to(4.)]);
    }

    #[test]
    fn a_key_keeps_its_name_when_shift_changes() {
        let name = |text, has_shift| {
            let pressed = Keystroke::parse(text).unwrap();
            name_of_key(&pressed, has_shift).to_owned()
        };

        assert_eq!(name("!", true), "1");
        assert_eq!(name("1", false), "1");
        // Some keyboards have a key for it.
        assert_eq!(name("!", false), "!");
        assert_eq!(name("shift-a", true), "a");
    }

    #[test]
    fn only_one_sign_is_a_symbol() {
        assert!(is_symbol("!"));
        assert!(!is_symbol("1"));
        assert!(!is_symbol("a"));
        assert!(!is_symbol("enter"));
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
