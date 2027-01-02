//! The mouse and the keyboard, as messages to a window.

use std::mem::take;
use std::ptr::null_mut;
use std::time::Duration;
use std::{mem, thread};

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DWMWA_CAPTION_BUTTON_BOUNDS;
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, MAPVK_VK_TO_VSC_EX, MapVirtualKeyW, SetActiveWindow, SetKeyboardState,
    VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME,
    VK_INSERT, VK_LBUTTON, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_MBUTTON, VK_MENU, VK_NEXT,
    VK_PRIOR, VK_RBUTTON, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP, VkKeyScanW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CS_DBLCLKS, GA_PARENT, GA_ROOT, GCL_STYLE, GUITHREADINFO, GWL_STYLE,
    GetAncestor, GetClassLongW, GetGUIThreadInfo, GetWindowThreadProcessId, HTBOTTOMRIGHT,
    HTCAPTION, HTCLIENT, HTCLOSE, HTLEFT, HTMAXBUTTON, HTMENU, HTMINBUTTON, HTTRANSPARENT,
    PostMessageW, SC_CLOSE, SC_MAXIMIZE, SC_RESTORE, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCMOUSEMOVE,
    WM_NULL, WM_RBUTTONDOWN, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_MAXIMIZE,
    WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WindowFromPoint,
};

use crate::platform::system::program_windows::menus::{close_menu_of, find_menu_under, open_menu};
use crate::platform::system::program_windows::{
    ProgramWindows, about_look, find_front, is_never_active, style_of, whole_place,
};
use crate::spot::Spot;
use crate::user_input::{Input, MouseButton};

/// In milliseconds. One that hangs is left alone.
const LONGEST_ANSWER: u32 = 200;
/// A window reads which keys are down when it gets to a message, and not when that was sent.
const TIME_TO_HANDLE: Duration = Duration::from_millis(8);
/// A program that is slower answers a question right before it takes its next message. So the second answer comes after the
/// key, and the third one after the letter that it types. One more for a program that takes them in another order.
const QUESTIONS_UNTIL_HANDLED: usize = 4;
/// Windows counts one step of a wheel as 120, and most programs scroll about 60 pixels for it.
const WHEEL_FOR_PIXEL: f32 = 2.;
const DOWN: u8 = 0x80;
/// For a key such as Caps Lock.
const TURNED_ON: u8 = 1;
const LONGEST_NAME_OF_F_KEY: u16 = 24;
/// How `VkKeyScanW` tells it.
const NEEDS_SHIFT: i16 = 0x100;
const NAMED_KEYS: [(&str, u16); 18] = [
    ("shift", VK_SHIFT),
    ("ctrl", VK_CONTROL),
    ("alt", VK_MENU),
    ("space", VK_SPACE),
    ("backspace", VK_BACK),
    ("enter", VK_RETURN),
    ("tab", VK_TAB),
    ("escape", VK_ESCAPE),
    ("insert", VK_INSERT),
    ("delete", VK_DELETE),
    ("up", VK_UP),
    ("down", VK_DOWN),
    ("left", VK_LEFT),
    ("right", VK_RIGHT),
    ("home", VK_HOME),
    ("end", VK_END),
    ("pageup", VK_PRIOR),
    ("pagedown", VK_NEXT),
];
/// Some programs ask for the one on the left, and others for both together.
const ON_THE_LEFT: [(u16, u16); 3] = [
    (VK_SHIFT, VK_LSHIFT),
    (VK_CONTROL, VK_LCONTROL),
    (VK_MENU, VK_LMENU),
];
/// On the part of the keyboard that came later, which a message tells.
const LATER_KEYS: [u16; 10] = [
    VK_INSERT, VK_DELETE, VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_HOME, VK_END, VK_PRIOR, VK_NEXT,
];

impl ProgramWindows {
    /// Places are on the last picture.
    pub(crate) fn act(&mut self, input: &Input) {
        match input {
            Input::Move { to } => self.move_to(*to),
            Input::Button {
                at,
                button,
                is_down,
                clicks,
            } => {
                self.move_to(*at);
                self.press(*at, *button, *is_down, *clicks);
            }
            Input::Scroll { at, right, down } => {
                self.scroll(*at, WM_MOUSEHWHEEL, *right);
                self.scroll(*at, WM_MOUSEWHEEL, -down);
            }
            Input::Key {
                name,
                text,
                is_down,
            } => self.press_key(name, text, *is_down),
            Input::Resize { width, height } => {
                self.wanted_size = Some((width.cast_signed(), height.cast_signed()));
                self.resize_main();
            }
        }
    }

    fn on_desktop(&self, spot: Spot) -> POINT {
        POINT {
            x: self.left_top.x + spot.x as i32,
            y: self.left_top.y + spot.y as i32,
        }
    }

    /// The window that hears about the mouse, and the part of it that is there.
    fn find_under(&self, place: POINT) -> Option<(HWND, u32)> {
        // One that holds on to the mouse also hears what happens next to it.
        let mut threads = self.main.into_iter().chain(find_front()).map(thread_of);
        if let Some(holder) = threads.find_map(|thread| thread.holds_mouse) {
            return Some((holder, HTCLIENT));
        }
        let mut under = some(unsafe { WindowFromPoint(place) })?;
        loop {
            let part = ask(under, WM_NCHITTEST, 0, as_pair(place.x, place.y));
            let part = part.map_or(HTCLIENT as i32, |part| part as i32);
            if part != HTTRANSPARENT {
                return Some((under, part.cast_unsigned()));
            }
            // It leaves the mouse to what is behind it, such as a text on a button.
            under = some(unsafe { GetAncestor(under, GA_PARENT) })?;
        }
    }

    fn move_to(&mut self, spot: Spot) {
        let place = self.on_desktop(spot);
        if let Some(menu) = find_menu_under(place) {
            menu.select(place);
            return;
        }
        let Some((window, part)) = self.find_under(place) else {
            return;
        };
        if part == HTCLIENT {
            let place = in_window(window, place);
            if self.held() == 0 {
                send(window, WM_MOUSEMOVE, 0, place);
            } else {
                self.send_while_held(window, WM_MOUSEMOVE, self.held(), place);
            }
        } else {
            send(
                window,
                WM_NCMOUSEMOVE,
                part as WPARAM,
                as_pair(place.x, place.y),
            );
        }
    }

    fn press(&mut self, at: Spot, button: MouseButton, is_down: bool, clicks: usize) {
        let place = self.on_desktop(at);
        self.buttons_down.retain(|down| *down != button);
        if is_down {
            self.buttons_down.push(button);
        }
        let (on_frame, on_menu) = (self.pressed_frame.take(), take(&mut self.has_pressed_menu));
        if let Some(menu) = find_menu_under(place) {
            self.has_pressed_menu = is_down;
            // The same press can have opened it, and chooses nothing then.
            if on_menu && !is_down {
                menu.choose(place);
            }
            return;
        }
        let has_closed_menu = is_down && self.main.is_some_and(close_menu_of);
        let found = self.find_under(place);
        let Some((window, part)) = found else {
            return;
        };
        if is_down {
            self.activate(window);
        }
        // Windows would then follow the real mouse of the user, and nothing else would arrive any more.
        if button == MouseButton::Left && is_frame(part) {
            let part = find_button_of_frame(window, place).unwrap_or(part);
            if is_down {
                self.pressed_frame = Some((window, part));
            } else if on_frame == Some((window, part)) {
                use_frame(window, part, clicks.is_multiple_of(2));
            }
            return;
        }
        if part == HTMENU {
            // A second click on the same menu closes it.
            if is_down && !has_closed_menu {
                open_menu(window, place);
            }
            return;
        }
        // For each button: down, up and down for the second time, in this order.
        let in_client = match button {
            MouseButton::Left => WM_LBUTTONDOWN,
            MouseButton::Right => WM_RBUTTONDOWN,
            MouseButton::Middle => WM_MBUTTONDOWN,
        };
        let wants_double = unsafe { GetClassLongW(window, GCL_STYLE) } & CS_DBLCLKS != 0;
        let what = match (is_down, clicks.is_multiple_of(2) && wants_double) {
            (true, true) => WM_LBUTTONDBLCLK - WM_LBUTTONDOWN,
            (true, false) => 0,
            (false, _) => WM_LBUTTONUP - WM_LBUTTONDOWN,
        };
        if part == HTCLIENT {
            let message = in_client + what;
            self.send_while_held(window, message, self.held(), in_window(window, place));
        } else {
            let message = in_client - WM_LBUTTONDOWN + WM_NCLBUTTONDOWN + what;
            let place = as_pair(place.x, place.y);
            self.send_while_held(window, message, part as WPARAM, place);
        }
    }

    /// The buttons and keys that are down, as a message about the mouse has them.
    fn held(&self) -> WPARAM {
        let button = |button, mark| {
            if self.buttons_down.contains(&button) {
                mark
            } else {
                0
            }
        };
        let key = |key, mark| {
            if self.keys_down.contains(&key) {
                mark
            } else {
                0
            }
        };
        button(MouseButton::Left, 0x1)
            | button(MouseButton::Right, 0x2)
            | button(MouseButton::Middle, 0x10)
            | key(VK_SHIFT, 0x4)
            | key(VK_CONTROL, 0x8)
    }

    fn scroll(&mut self, at: Spot, message: u32, pixels: f32) {
        let turned = (pixels * WHEEL_FOR_PIXEL) as i16;
        let place = self.on_desktop(at);
        let Some((window, _)) = self.find_under(place).filter(|_| turned != 0) else {
            return;
        };
        let turned = usize::from(turned.cast_unsigned()) << 16;
        let place = as_pair(place.x, place.y);
        self.send_while_held(window, message, self.held() | turned, place);
    }

    fn press_key(&mut self, name: &str, text: &str, is_down: bool) {
        let Some(front) = find_front() else {
            return;
        };
        let thread = thread_of(front);
        let window = thread.has_focus.or(thread.is_active).unwrap_or(front);
        let Some((key, needs_shift)) = find_key(name) else {
            // No key of this keyboard types it.
            for unit in text.encode_utf16().filter(|_| is_down) {
                send(window, WM_CHAR, usize::from(unit), 1);
            }
            return;
        };
        let was_down = self.keys_down.contains(&key);
        self.keys_down.retain(|down| *down != key);
        if is_down {
            self.keys_down.push(key);
        }
        let has_alt = key == VK_MENU || self.keys_down.contains(&VK_MENU);
        let message = match (has_alt && !self.keys_down.contains(&VK_CONTROL), is_down) {
            (true, true) => WM_SYSKEYDOWN,
            (true, false) => WM_SYSKEYUP,
            (false, true) => WM_KEYDOWN,
            (false, false) => WM_KEYUP,
        };
        let place = unsafe { MapVirtualKeyW(key.into(), MAPVK_VK_TO_VSC_EX) } & 0xFF;
        let mark = |is_so: bool, bit: u32| u32::from(is_so) << bit;
        let about = 1
            | place << 16
            | mark(LATER_KEYS.contains(&key), 24)
            | mark(has_alt && key != VK_MENU, 29)
            | mark(was_down, 30)
            | mark(!is_down, 31);
        self.typed = Typed {
            has_shift: needs_shift,
            has_caps_lock: has_caps_lock(text, self.keys_down.contains(&VK_SHIFT)),
        };
        self.send_while_held(window, message, key.into(), about as LPARAM);
        self.typed = Typed::default();
    }

    /// Programs also ask Windows which keys and buttons are down.
    fn send_while_held(&mut self, window: HWND, message: u32, first: WPARAM, second: LPARAM) {
        self.share_keys_with(window);
        let mut keys = [0; 256];
        unsafe { GetKeyboardState(keys.as_mut_ptr()) };
        keys.iter_mut().for_each(|key| *key &= !DOWN);
        let buttons = self.buttons_down.iter().map(|button| match button {
            MouseButton::Left => VK_LBUTTON,
            MouseButton::Right => VK_RBUTTON,
            MouseButton::Middle => VK_MBUTTON,
        });
        let shift = self.typed.has_shift.then_some(VK_SHIFT);
        let down = buttons.chain(self.keys_down.iter().copied()).chain(shift);
        for key in down {
            keys[usize::from(key)] |= DOWN;
            if let Some((_, left)) = ON_THE_LEFT.iter().find(|(both, _)| *both == key) {
                keys[usize::from(*left)] |= DOWN;
            }
        }
        keys[usize::from(VK_CAPITAL)] = if self.typed.has_caps_lock {
            TURNED_ON
        } else {
            0
        };
        unsafe { SetKeyboardState(keys.as_ptr()) };
        send(window, message, first, second);
        thread::sleep(TIME_TO_HANDLE);
        for _ in 0..QUESTIONS_UNTIL_HANDLED {
            ask(window, WM_NULL, 0, 0);
        }
    }

    /// Windows keeps for each thread which keys are down. Sharing it for only a moment lets a program miss that one came up.
    fn share_keys_with(&mut self, window: HWND) {
        let (own, other) = (unsafe { GetCurrentThreadId() }, number_of_thread(window));
        if self.shares_keys_with == Some(other) {
            return;
        }
        if let Some(earlier) = self.shares_keys_with.take() {
            unsafe { AttachThreadInput(own, earlier, 0) };
        }
        let is_shared = unsafe { AttachThreadInput(own, other, 1) } != 0;
        self.shares_keys_with = is_shared.then_some(other);
    }

    fn activate(&mut self, window: HWND) {
        let window = unsafe { GetAncestor(window, GA_ROOT) };
        if is_never_active(window) || thread_of(window).is_active == Some(window) {
            return;
        }
        self.share_keys_with(window);
        unsafe {
            BringWindowToTop(window);
            SetActiveWindow(window);
        }
    }
}

/// What the key that is sent now needs, next to the keys that are down.
#[derive(Default)]
pub(super) struct Typed {
    /// It types a symbol that is on a key together with another one.
    has_shift: bool,
    has_caps_lock: bool,
}

/// Nobody tells about Caps Lock, but a letter shows it.
fn has_caps_lock(text: &str, has_shift: bool) -> bool {
    let mut letters = text.chars();
    let (Some(letter), None) = (letters.next(), letters.next()) else {
        return false;
    };
    letter.is_alphabetic() && letter.is_uppercase() != has_shift
}

/// The title, its buttons, and the edges to change the size with. Not a menu or a scroll bar, which work by themselves.
fn is_frame(part: u32) -> bool {
    matches!(part, HTCAPTION | HTMINBUTTON | HTMAXBUTTON | HTCLOSE)
        || (HTLEFT..=HTBOTTOMRIGHT).contains(&part)
}

/// Out of sight, Windows draws the buttons of a title in another place than where it says they are.
fn find_button_of_frame(window: HWND, place: POINT) -> Option<u32> {
    let whole = whole_place(window);
    let all = about_look(window, DWMWA_CAPTION_BUTTON_BOUNDS)?;
    let (x, y) = (place.x - whole.left, place.y - whole.top);
    let is_there = (all.left..all.right).contains(&x) && (all.top..all.bottom).contains(&y);
    let has_all = style_of(window, GWL_STYLE) & (WS_MINIMIZEBOX | WS_MAXIMIZEBOX) != 0;
    let parts: &[u32] = if has_all {
        &[HTMINBUTTON, HTMAXBUTTON, HTCLOSE]
    } else {
        &[HTCLOSE]
    };
    let number = (x - all.left) * parts.len() as i32 / (all.right - all.left).max(1);
    parts.get(number as usize).copied().filter(|_| is_there)
}

/// What a click on the frame does. Nothing could bring back a window that is made small, so that button does nothing.
fn use_frame(window: HWND, part: u32, is_double: bool) {
    let style = style_of(window, GWL_STYLE);
    let changes_size = part == HTMAXBUTTON || part == HTCAPTION && is_double;
    let what = match part {
        HTCLOSE => SC_CLOSE,
        _ if !changes_size || style & WS_MAXIMIZEBOX == 0 => return,
        _ if style & WS_MAXIMIZE != 0 => SC_RESTORE,
        _ => SC_MAXIMIZE,
    };
    send(window, WM_SYSCOMMAND, what as WPARAM, 0);
}

pub(super) struct AboutThread {
    pub(super) has_menu_open: Option<HWND>,
    holds_mouse: Option<HWND>,
    has_focus: Option<HWND>,
    is_active: Option<HWND>,
}

/// What Windows knows about the thread of a window.
pub(super) fn thread_of(window: HWND) -> AboutThread {
    let mut about = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..unsafe { mem::zeroed() }
    };
    unsafe { GetGUIThreadInfo(number_of_thread(window), &raw mut about) };
    AboutThread {
        has_menu_open: some(about.hwndMenuOwner),
        holds_mouse: some(about.hwndCapture),
        has_focus: some(about.hwndFocus),
        is_active: some(about.hwndActive),
    }
}

fn some(window: HWND) -> Option<HWND> {
    (!window.is_null()).then_some(window)
}

fn number_of_thread(window: HWND) -> u32 {
    unsafe { GetWindowThreadProcessId(window, null_mut()) }
}

pub(super) fn send(window: HWND, message: u32, first: WPARAM, second: LPARAM) {
    // It can be gone by now.
    unsafe { PostMessageW(window, message, first, second) };
}

/// Null when it doesn't answer.
pub(super) fn ask(window: HWND, message: u32, first: WPARAM, second: LPARAM) -> Option<usize> {
    let mut answer = 0;
    let (how, longest) = (SMTO_ABORTIFHUNG, LONGEST_ANSWER);
    let has_answered = unsafe {
        SendMessageTimeoutW(
            window,
            message,
            first,
            second,
            how,
            longest,
            &raw mut answer,
        )
    };
    (has_answered != 0).then_some(answer)
}

fn in_window(window: HWND, mut place: POINT) -> LPARAM {
    unsafe { ScreenToClient(window, &raw mut place) };
    as_pair(place.x, place.y)
}

/// How messages have a place.
fn as_pair(x: i32, y: i32) -> LPARAM {
    ((y as u16 as u32) << 16 | x as u16 as u32) as i32 as LPARAM
}

/// With whether it needs Shift. Keys are named as in GPUI. Null for one that this keyboard doesn't have.
fn find_key(name: &str) -> Option<(u16, bool)> {
    if let Some((_, key)) = NAMED_KEYS.iter().find(|(known, _)| *known == name) {
        return Some((*key, false));
    }
    let number = name
        .strip_prefix('f')
        .and_then(|number| number.parse().ok());
    if let Some(number @ 1..=LONGEST_NAME_OF_F_KEY) = number {
        return Some((VK_F1 + number - 1, false));
    }
    let mut units = name.encode_utf16();
    let (Some(unit), None) = (units.next(), units.next()) else {
        return None;
    };
    let found = unsafe { VkKeyScanW(unit) };
    (found != -1).then(|| (found.cast_unsigned() & 0xFF, found & NEEDS_SHIFT != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_names_that_the_window_gives_them() {
        assert_eq!(find_key("a"), Some((0x41, false)));
        assert_eq!(find_key("1"), Some((0x31, false)));
        assert_eq!(find_key("pagedown"), Some((VK_NEXT, false)));
        assert_eq!(find_key("f"), Some((0x46, false)));
        assert_eq!(find_key("f12"), Some((0x7B, false)));
        assert_eq!(find_key("f25"), None);
        assert_eq!(find_key("漢"), None);
    }

    #[test]
    fn a_letter_shows_whether_caps_lock_is_on() {
        assert!(has_caps_lock("A", false));
        assert!(has_caps_lock("a", true));
        assert!(!has_caps_lock("A", true));
        assert!(!has_caps_lock("!", false));
        assert!(!has_caps_lock("", true));
    }

    #[test]
    fn a_place_can_be_left_of_the_screen() {
        assert_eq!(as_pair(3, 5), 0x0005_0003);
        assert_eq!(as_pair(-1, 5) as u32, 0x0005_FFFF);
        assert_eq!(as_pair(3, -1), -0x1_0000 + 3);
    }
}
