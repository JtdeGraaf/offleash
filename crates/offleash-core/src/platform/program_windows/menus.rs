//! Clicks on a menu that Windows draws. Windows follows the real mouse of the user there, so they become keys.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RETURN, VK_RIGHT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetMenu, HMENU, MenuItemFromPoint, SC_KEYMENU, WM_CANCELMODE, WM_KEYDOWN,
    WM_SYSCOMMAND, WindowFromPoint,
};

use crate::platform::system::program_windows::input::{ask, send, thread_of};

/// What Windows calls the window of an open menu.
const CLASS_OF_MENU: &str = "#32768";
/// Windows knows these two, but its libraries have no name for them.
const ASK_FOR_MENU: u32 = 0x1E1;
const SELECT_ITEM: u32 = 0x1E5;

/// An open menu.
#[derive(Clone, Copy)]
pub(super) struct Menu(HWND);

pub(super) fn find_menu_under(place: POINT) -> Option<Menu> {
    let window = unsafe { WindowFromPoint(place) };
    let mut name = [0; CLASS_OF_MENU.len() + 1];
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    let name = String::from_utf16_lossy(&name[..length as usize]);
    (name == CLASS_OF_MENU).then_some(Menu(window))
}

impl Menu {
    /// False when there is nothing to select.
    pub(super) fn select(self, place: POINT) -> bool {
        let items = ask(self.0, ASK_FOR_MENU, 0, 0).unwrap_or_default() as HMENU;
        let Some(item) = find_item(null_mut(), items, place) else {
            return false;
        };
        ask(self.0, SELECT_ITEM, item, 0);
        true
    }

    pub(super) fn choose(self, place: POINT) {
        if self.select(place) {
            send(self.0, WM_KEYDOWN, VK_RETURN.into(), 1);
        }
    }
}

/// False when no menu of this window was open.
pub(super) fn close_menu_of(window: HWND) -> bool {
    let Some(owner) = thread_of(window).has_menu_open else {
        return false;
    };
    ask(owner, WM_CANCELMODE, 0, 0);
    true
}

/// A menu in the bar below the title.
pub(super) fn open_menu(window: HWND, place: POINT) {
    let Some(number) = find_item(window, unsafe { GetMenu(window) }, place) else {
        return;
    };
    send(window, WM_SYSCOMMAND, SC_KEYMENU as usize, 0);
    for _ in 0..number {
        send(window, WM_KEYDOWN, VK_RIGHT.into(), 1);
    }
    send(window, WM_KEYDOWN, VK_DOWN.into(), 1);
}

/// The window is null for an open menu.
fn find_item(window: HWND, menu: HMENU, place: POINT) -> Option<usize> {
    let found = unsafe { MenuItemFromPoint(window, menu, place) };
    usize::try_from(found).ok()
}
