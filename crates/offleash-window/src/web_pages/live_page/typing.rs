//! Passes on what the user types in a page, and copies and pastes.

use std::ops::Range;

use gpui_kit::{
    Bounds, Context, EntityInputHandler, KeyDownEvent, Pixels, Point, UTF16Selection, Window,
};
use offleash_core::web_apps::keys::Key;
use offleash_core::web_apps::live::Input;

use crate::web_pages::live_page::{Did, News, Picked, ShownPage};

impl ShownPage {
    /// Letters come as text, also those that need more than one key.
    pub(super) fn press_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pressed = &event.keystroke;
        let key = Key {
            name: pressed.key.clone(),
            shift: pressed.modifiers.shift,
            ctrl: pressed.modifiers.control,
            alt: pressed.modifiers.alt,
        };
        let is_shortcut = key.ctrl && !key.alt && !key.shift;
        match key.name.as_str() {
            // The page gets nothing while something of it is open.
            name if self.press_key_in_question(name, cx) || self.press_key_in_list(name, cx) => {}
            "escape" if self.picks.is_some() => cx.emit(Picked::Nothing),
            "f5" => self.do_as_user(Did::Reload, cx),
            "r" if is_shortcut => self.do_as_user(Did::Reload, cx),
            "left" if key.alt => self.do_as_user(Did::GoBack, cx),
            "c" if is_shortcut => self.copy(),
            "x" if is_shortcut && self.question.is_none() => {
                self.do_next(|page| {
                    Some(page.cut())
                        .filter(|text| !text.is_empty())
                        .map(News::Cut)
                });
            }
            "v" if is_shortcut => {
                let copied = cx.read_from_clipboard().and_then(|copied| copied.text());
                if let Some(text) = copied {
                    self.send(Input::Text(text));
                }
            }
            _ if key.is_known() => self.send(Input::Key(key)),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn copy(&self) {
        self.do_next(|page| Some(News::Copied(page.selected_text())));
    }
}

/// The page itself knows its text, so this only passes on what is typed.
impl EntityInputHandler for ShownPage {
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        if !text.is_empty() && self.choosing.is_none() {
            self.send(Input::Text(text.to_owned()));
        }
    }

    /// Text that is not finished yet is not shown.
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
