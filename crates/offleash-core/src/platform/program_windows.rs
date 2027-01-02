//! Uses the windows of other programs on the desktop that this program runs on, also when that is never on screen.
//!
//! The mouse and the keyboard of the user can't reach such a desktop, so a window gets the messages that they would have
//! caused. The user's own mouse never moves. A program that asks Windows itself where the mouse is, hears about that one.
#![expect(unsafe_code, reason = "no library offers these in a safe way")]

mod input;
mod menus;

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GdiFlush, SelectObject,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetWindow, GetWindowLongW, GetWindowRect,
    IsIconic, IsWindowVisible, PW_RENDERFULLCONTENT, SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, ShowWindowAsync,
    WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_MAXIMIZE, WS_THICKFRAME,
};
use windows_sys::core::BOOL;

use crate::platform::Look;
use crate::platform::system::program_windows::input::Typed;
use crate::user_input::MouseButton;

/// All windows on this desktop together, as if they were one.
#[derive(Default)]
pub(crate) struct ProgramWindows {
    /// The first one that came. Others are drawn over it.
    main: Option<HWND>,
    /// How large the main window has to be. Null until someone says so.
    wanted_size: Option<(i32, i32)>,
    /// Where the last picture was on the desktop.
    left_top: POINT,
    /// The thread that hears which keys are down. Null until it is needed.
    shares_keys_with: Option<u32>,
    keys_down: Vec<u16>,
    buttons_down: Vec<MouseButton>,
    typed: Typed,
    /// The part of the frame that the left button went down on, until it comes up.
    pressed_frame: Option<(HWND, u32)>,
    has_pressed_menu: bool,
    /// Other windows that were put over the main one. That happens once, so a program can still move them.
    placed: Vec<HWND>,
}

struct Window {
    handle: HWND,
    /// Without the edge that nobody sees.
    shown: RECT,
}

impl ProgramWindows {
    pub(crate) fn new() -> Self {
        // Otherwise Windows gives other sizes than the program has. It fails when this program said so already.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        Self::default()
    }

    /// Null while there is no window.
    pub(crate) fn look(&mut self) -> Option<Look> {
        let windows = find_windows();
        let is_there = |handle| windows.iter().any(|window| window.handle == handle);
        if !self.main.is_some_and(is_there) {
            let mut main = windows.iter().rev();
            let main = main.find(|window| unsafe { GetWindow(window.handle, GW_OWNER) }.is_null());
            self.main = main.or(windows.last()).map(|window| window.handle);
            self.resize_main();
        }
        self.place_others(&windows);
        let area = self.find_area(&windows)?;
        self.left_top = POINT {
            x: area.left,
            y: area.top,
        };
        let mut look = Look::new(
            (area.right - area.left) as usize,
            (area.bottom - area.top) as usize,
        );
        // The one in front is the first.
        for window in windows.iter().rev() {
            draw(window, &area, &mut look);
        }
        Some(look)
    }

    /// The main window, and around it whatever has a title. A menu doesn't make the picture larger, or all of it would jump.
    fn find_area(&self, windows: &[Window]) -> Option<RECT> {
        let main = windows
            .iter()
            .find(|window| Some(window.handle) == self.main)?;
        // One that was just put elsewhere is there the next time. Some programs hide one far away from the screen.
        let titled = windows
            .iter()
            .filter(|window| has_title(window) && touch(&window.shown, &main.shown));
        Some(titled.fold(main.shown, |area, window| RECT {
            left: area.left.min(window.shown.left),
            top: area.top.min(window.shown.top),
            right: area.right.max(window.shown.right),
            bottom: area.bottom.max(window.shown.bottom),
        }))
    }

    /// Windows chooses where a second window comes, and that is another place in each version. In the middle of the main one,
    /// a click is at the same spot in both.
    fn place_others(&mut self, windows: &[Window]) {
        let is_there = |handle: &HWND| windows.iter().any(|window| window.handle == *handle);
        self.placed.retain(is_there);
        let main = windows
            .iter()
            .find(|window| Some(window.handle) == self.main);
        let Some(main) = main else {
            return;
        };
        let others = windows
            .iter()
            .filter(|window| window.handle != main.handle && has_title(window));
        for window in others {
            if self.placed.contains(&window.handle) {
                continue;
            }
            self.placed.push(window.handle);
            let is_beside = style_of(window.handle, GWL_EXSTYLE) & WS_EX_TOOLWINDOW != 0;
            if is_beside && touch(&window.shown, &main.shown) {
                continue;
            }
            let (left, top) = in_middle(&whole_place(window.handle), &main.shown);
            let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            unsafe { SetWindowPos(window.handle, null_mut(), left, top, 0, 0, how) };
        }
    }

    /// Only one that the user could make larger with the mouse.
    fn resize_main(&self) {
        let (Some(main), Some((width, height))) = (self.main, self.wanted_size) else {
            return;
        };
        let style = style_of(main, GWL_STYLE);
        if style & WS_THICKFRAME == 0 || style & WS_MAXIMIZE != 0 {
            return;
        }
        let (whole, shown) = (whole_place(main), shown_part(main));
        let width = width + (whole.right - whole.left) - (shown.right - shown.left);
        let height = height + (whole.bottom - whole.top) - (shown.bottom - shown.top);
        let how = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        unsafe { SetWindowPos(main, null_mut(), 0, 0, width, height, how) };
    }
}

/// The one in front comes first.
fn find_windows() -> Vec<Window> {
    extern "system" fn take(handle: HWND, found: LPARAM) -> BOOL {
        // Safe, because `found` is the list below, which is there until Windows told all of them.
        unsafe { &mut *(found as *mut Vec<HWND>) }.push(handle);
        1
    }
    let mut handles: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(take), (&raw mut handles) as LPARAM) };
    let windows = handles.into_iter().filter_map(|handle| {
        if unsafe { IsWindowVisible(handle) } == 0 {
            return None;
        }
        if unsafe { IsIconic(handle) } != 0 {
            // Nothing else could bring it back here.
            unsafe { ShowWindowAsync(handle, SW_SHOWNOACTIVATE) };
            return None;
        }
        let shown = shown_part(handle);
        let is_empty = shown.right <= shown.left || shown.bottom <= shown.top;
        (!is_empty).then_some(Window { handle, shown })
    });
    windows.collect()
}

fn find_front() -> Option<HWND> {
    let windows = find_windows().into_iter().map(|window| window.handle);
    windows.into_iter().find(|window| !is_never_active(*window))
}

fn has_title(window: &Window) -> bool {
    style_of(window.handle, GWL_STYLE) & WS_CAPTION == WS_CAPTION && !is_never_active(window.handle)
}

fn touch(one: &RECT, other: &RECT) -> bool {
    one.left < other.right
        && other.left < one.right
        && one.top < other.bottom
        && other.top < one.bottom
}

/// The left and the top of a window then. Its title is always in sight.
fn in_middle(window: &RECT, main: &RECT) -> (i32, i32) {
    let left = i32::midpoint(main.left, main.right) - (window.right - window.left) / 2;
    let top = i32::midpoint(main.top, main.bottom) - (window.bottom - window.top) / 2;
    (left.max(main.left), top.max(main.top))
}

fn is_never_active(window: HWND) -> bool {
    style_of(window, GWL_EXSTYLE) & WS_EX_NOACTIVATE != 0
}

fn style_of(window: HWND, which: i32) -> u32 {
    unsafe { GetWindowLongW(window, which) }.cast_unsigned()
}

fn whole_place(window: HWND) -> RECT {
    let mut place = RECT::default();
    unsafe { GetWindowRect(window, &raw mut place) };
    place
}

/// Most windows have an edge that nobody sees, to change their size with.
fn shown_part(window: HWND) -> RECT {
    about_look(window, DWMWA_EXTENDED_FRAME_BOUNDS).unwrap_or_else(|| whole_place(window))
}

/// A place that only the part of Windows that draws the windows knows.
fn about_look(window: HWND, which: i32) -> Option<RECT> {
    let mut place = RECT::default();
    let (size, which) = (size_of::<RECT>() as u32, which as u32);
    let answer =
        unsafe { DwmGetWindowAttribute(window, which, (&raw mut place).cast::<c_void>(), size) };
    (answer == 0).then_some(place)
}

fn draw(window: &Window, area: &RECT, look: &mut Look) {
    let whole = whole_place(window.handle);
    let (width, height) = (whole.right - whole.left, whole.bottom - whole.top);
    if width <= 0 || height <= 0 {
        return;
    }
    let about = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // The first row is the top one.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels: *mut c_void = null_mut();
    unsafe {
        let canvas = CreateCompatibleDC(null_mut());
        let bitmap = CreateDIBSection(
            canvas,
            &raw const about,
            DIB_RGB_COLORS,
            &raw mut pixels,
            null_mut(),
            0,
        );
        if !bitmap.is_null() {
            let before = SelectObject(canvas, bitmap);
            if PrintWindow(window.handle, canvas, PW_RENDERFULLCONTENT) != 0 {
                GdiFlush();
                let size = width as usize * height as usize * Look::BYTES;
                // Safe, because Windows made room for exactly this many, until the bitmap is deleted below.
                let pixels = std::slice::from_raw_parts(pixels.cast::<u8>(), size);
                let shown = &window.shown;
                let from = (
                    (shown.left - whole.left).max(0) as usize,
                    (shown.top - whole.top).max(0) as usize,
                );
                let size = (
                    (shown.right - shown.left).min(width) as usize,
                    (shown.bottom - shown.top).min(height) as usize,
                );
                let to = (shown.left - area.left, shown.top - area.top);
                look.put(pixels, width as usize, from, size, to);
            }
            SelectObject(canvas, before);
            DeleteObject(bitmap);
        }
        DeleteDC(canvas);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: RECT = RECT {
        left: 100,
        top: 100,
        right: 900,
        bottom: 700,
    };

    #[test]
    fn a_second_window_comes_in_the_middle_with_its_title_in_sight() {
        let sized = |width, height| RECT {
            left: -32000,
            top: -32000,
            right: width - 32000,
            bottom: height - 32000,
        };

        assert_eq!(in_middle(&sized(200, 100), &MAIN), (400, 350));
        assert_eq!(in_middle(&sized(2000, 100), &MAIN), (100, 350));
        assert!(!touch(&sized(200, 100), &MAIN));
        assert!(touch(&MAIN, &MAIN));
    }
}
