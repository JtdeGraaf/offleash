//! The mouse, as messages to a window.

use std::ptr::null_mut;
use std::time::Duration;
use std::{mem, thread};

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, SetActiveWindow, SetKeyboardState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CS_DBLCLKS, GA_ROOT, GCL_STYLE, GUITHREADINFO, GetAncestor, GetClassLongW,
    GetGUIThreadInfo, GetWindowThreadProcessId, HTCLIENT, PostMessageW, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCMOUSEMOVE,
    WM_RBUTTONDOWN, WindowFromPoint,
};

use crate::platform::system::program_windows::{ProgramWindows, find_front, is_never_active};
use crate::spot::Spot;
use crate::user_input::{Input, MouseButton};

/// In milliseconds. One that hangs is left alone.
const LONGEST_ANSWER: u32 = 200;
/// A window reads which buttons are down when it gets to a message, and not when that was sent.
const TIME_TO_HANDLE: Duration = Duration::from_millis(8);
/// Windows counts one step of a wheel as 120, and most programs scroll about 60 pixels for it.
const WHEEL_FOR_PIXEL: f32 = 2.;
const DOWN: u8 = 0x80;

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
            Input::Key { .. } => {}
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
        let under = some(unsafe { WindowFromPoint(place) })?;
        let part = ask(under, WM_NCHITTEST, 0, as_pair(place.x, place.y));
        Some((under, part.map_or(HTCLIENT, |part| part as u32)))
    }

    fn move_to(&mut self, spot: Spot) {
        let place = self.on_desktop(spot);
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
        let found = self.find_under(place);
        self.buttons_down.retain(|down| *down != button);
        if is_down {
            self.buttons_down.push(button);
        }
        let Some((window, part)) = found else {
            return;
        };
        if is_down {
            self.activate(window);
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

    /// The buttons that are down, as a message about the mouse has them.
    fn held(&self) -> WPARAM {
        let button = |button, mark| {
            if self.buttons_down.contains(&button) {
                mark
            } else {
                0
            }
        };
        button(MouseButton::Left, 0x1)
            | button(MouseButton::Right, 0x2)
            | button(MouseButton::Middle, 0x10)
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

    /// Programs also ask Windows which buttons are down.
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
        for key in buttons {
            keys[usize::from(key)] |= DOWN;
        }
        unsafe { SetKeyboardState(keys.as_ptr()) };
        send(window, message, first, second);
        thread::sleep(TIME_TO_HANDLE);
    }

    /// Windows keeps for each thread which keys and buttons are down. Sharing it for only a moment lets a program miss that one came up.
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

struct AboutThread {
    holds_mouse: Option<HWND>,
    is_active: Option<HWND>,
}

/// What Windows knows about the thread of a window.
fn thread_of(window: HWND) -> AboutThread {
    let mut about = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..unsafe { mem::zeroed() }
    };
    unsafe { GetGUIThreadInfo(number_of_thread(window), &raw mut about) };
    AboutThread {
        holds_mouse: some(about.hwndCapture),
        is_active: some(about.hwndActive),
    }
}

fn some(window: HWND) -> Option<HWND> {
    (!window.is_null()).then_some(window)
}

fn number_of_thread(window: HWND) -> u32 {
    unsafe { GetWindowThreadProcessId(window, null_mut()) }
}

fn send(window: HWND, message: u32, first: WPARAM, second: LPARAM) {
    // It can be gone by now.
    unsafe { PostMessageW(window, message, first, second) };
}

/// Null when it doesn't answer.
fn ask(window: HWND, message: u32, first: WPARAM, second: LPARAM) -> Option<usize> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_can_be_left_of_the_screen() {
        assert_eq!(as_pair(3, 5), 0x0005_0003);
        assert_eq!(as_pair(-1, 5) as u32, 0x0005_FFFF);
        assert_eq!(as_pair(3, -1), -0x1_0000 + 3);
    }
}
