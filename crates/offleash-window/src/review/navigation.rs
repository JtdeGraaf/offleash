use std::ops::Range;

use gpui_kit::component::diff::{DiffLinePosition, DiffSide, DiffTextPosition};
use gpui_kit::{App, Context};
use offleash_core::index::Place;
use rust_i18n::t;

use crate::peek::{Peek, position_of};
use crate::review::live::jump_to_line;
use crate::review::{Content, Review, ShownPlace};

/// A place in the code to come back to.
pub(super) enum Spot {
    /// Null at the very top.
    Changes(Option<DiffLinePosition>),
    File(Place),
}

impl Review {
    /// Goes to a line, or to the changes in a file.
    pub fn show_place(&mut self, place: Option<ShownPlace>, cx: &mut Context<Self>) {
        let (Some(place), Content::Changes(live)) = (place, &self.content) else {
            return;
        };
        self.is_following = false;
        if place.line.is_none() && live.files.contains_key(&place.path) {
            self.show_change(&place.path, cx);
            return;
        }
        let place = Place {
            path: place.path,
            line: place.line.unwrap_or(1),
        };
        self.go_to(&place, cx);
    }

    /// The same line on the new side, when it is an unchanged line on the old side.
    pub(super) fn as_new_line(&self, position: DiffLinePosition) -> DiffLinePosition {
        let Content::Changes(live) = &self.content else {
            return position;
        };
        if position.side() == DiffSide::Modified {
            return position;
        }
        let path = position.path().clone();
        let change = live.changes.files().iter().find(|one| path == one.path);
        match change.and_then(|change| change.new_line_of(position.line())) {
            Some(line) => DiffLinePosition::new(path, DiffSide::Modified, line),
            None => position,
        }
    }

    pub(super) fn point_at(&mut self, position: Option<&DiffTextPosition>, cx: &mut Context<Self>) {
        let link = position.and_then(|position| self.find_link(position));
        if self.link != link {
            self.link = link;
            cx.notify();
        }
    }

    pub(super) fn find_link(
        &self,
        position: &DiffTextPosition,
    ) -> Option<(DiffLinePosition, Range<usize>)> {
        let line = position.position();
        // The index knows the code as it is now, not the removed lines.
        if line.side() != DiffSide::Modified {
            return None;
        }
        let Content::Changes(live) = &self.content else {
            return None;
        };
        let columns = live
            .index
            .find_link(line.path(), line.line(), position.offset())?;
        Some((line.clone(), columns))
    }

    pub(super) fn follow_link(&mut self, position: &DiffTextPosition, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let line = position.position();
        let places = live
            .index
            .follow_link(line.path(), line.line(), position.offset());
        match places.as_slice() {
            [] => self.peek = Some(Peek::Message(t!("review.no_usages").to_string().into())),
            [place] => self.go_to(place, cx),
            _ => self.peek = Some(Peek::Choice(places)),
        }
        cx.notify();
    }

    pub(super) fn go_to(&mut self, place: &Place, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        let Content::Changes(live) = &self.content else {
            return;
        };
        let position = position_of(place);
        if live.diff.read(cx).has_line(&position) {
            let lines_above = live.settings.lines_above_edit;
            live.diff.update(cx, |diff, cx| {
                jump_to_line(diff, &position, lines_above, cx);
            });
            self.peek = None;
        } else {
            self.peek = Some(Peek::at(&live.root, place, cx));
        }
        self.pause_following(cx);
        cx.notify();
    }

    pub(super) fn show_change(&mut self, path: &str, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        if let Content::Changes(live) = &self.content {
            live.diff.update(cx, |diff, cx| {
                diff.set_file_collapsed(path, false, cx);
                diff.scroll_to_file(path, cx);
            });
        }
        self.peek = None;
        self.pause_following(cx);
        cx.notify();
    }

    pub(super) fn open_file(&mut self, path: &str, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        let place = Place {
            path: path.to_owned(),
            line: 1,
        };
        self.return_to(Spot::File(place), cx);
    }

    pub(super) fn remember_spot(&mut self, cx: &App) {
        if let Some(spot) = self.current_spot(cx) {
            self.history.leave(spot);
        }
    }

    pub(super) fn current_spot(&self, cx: &App) -> Option<Spot> {
        let Content::Changes(live) = &self.content else {
            return None;
        };
        let Some(Peek::File(file)) = &self.peek else {
            let top = live.diff.read(cx).top_visible_line(DiffSide::Modified);
            return Some(Spot::Changes(top));
        };
        let file = file.read(cx);
        Some(Spot::File(Place {
            path: file.files().first()?.path().to_string(),
            line: file
                .top_visible_line(DiffSide::Modified)
                .map_or(1, |top| top.line()),
        }))
    }

    pub(super) fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(current) = self.current_spot(cx) else {
            return;
        };
        if let Some(spot) = self.history.go_back(current) {
            self.return_to(spot, cx);
        }
    }

    pub(super) fn go_forward(&mut self, cx: &mut Context<Self>) {
        let Some(current) = self.current_spot(cx) else {
            return;
        };
        if let Some(spot) = self.history.go_forward(current) {
            self.return_to(spot, cx);
        }
    }

    pub(super) fn return_to(&mut self, spot: Spot, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        self.peek = match spot {
            Spot::File(place) => Some(Peek::at(&live.root, &place, cx)),
            Spot::Changes(top) => {
                match top {
                    Some(line) => live
                        .diff
                        .update(cx, |diff, cx| diff.scroll_to_line(line, cx)),
                    None => live.scroll_to_top(cx),
                }
                None
            }
        };
        self.pause_following(cx);
        cx.notify();
    }
}
