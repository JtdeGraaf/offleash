use std::ops::Range;

use gpui_kit::component::diff::{DiffLinePosition, DiffSide, DiffState, DiffTextPosition};
use gpui_kit::{App, Context, Entity};
use offleash_core::index::Place;
use rust_i18n::t;

use crate::peek::{Peek, position_of};
use crate::review::groups::Page;
use crate::review::live::{jump_to_line, scroll_to_top};
use crate::review::{Content, Review, ShownPlace};

/// A place in the code to come back to.
pub(super) enum Spot {
    Overview,
    /// Null at the very top.
    Changes(Option<DiffLinePosition>),
    /// A group by its first file, because its number can change with every edit.
    Group(String, Option<DiffLinePosition>),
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
            self.show_file_in_group(&place.path, cx);
            return;
        }
        let place = Place {
            path: place.path,
            line: place.line.unwrap_or(1),
        };
        self.show_line(position_of(&place), cx);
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
        match live
            .find_change(&path)
            .and_then(|change| change.new_line_of(position.line()))
        {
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
        // Such as a variable, or a call into a library.
        if self.find_link(position).is_none() {
            return;
        }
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

    /// Follows a link. The reader keeps their place when it leads outside the code on screen.
    pub(super) fn go_to(&mut self, place: &Place, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        let Content::Changes(live) = &self.content else {
            return;
        };
        let position = position_of(place);
        let shown = live
            .shown_diff()
            .filter(|diff| diff.read(cx).has_line(&position));
        self.peek = match shown {
            Some(diff) => {
                let lines_above = live.settings.lines_above_edit;
                diff.update(cx, |diff, cx| {
                    jump_to_line(diff, &position, lines_above, cx)
                });
                None
            }
            None => Some(Peek::at(&live.root, place, cx)),
        };
        self.pause_following(cx);
        cx.notify();
    }

    /// Goes to a line between all changes when they are on screen, or else in its group. Code that is not among the
    /// changes opens below them.
    pub(super) fn show_line(&mut self, position: DiffLinePosition, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        let Content::Changes(live) = &self.content else {
            return;
        };
        let group = live.group_of(position.path());
        let shows_all = matches!(live.page, Page::AllChanges);
        if live.diff.read(cx).has_line(&position) && (shows_all || group.is_some()) {
            if let Some(number) = group.filter(|_| !shows_all) {
                self.open_group(number, cx);
            }
            if let Content::Changes(live) = &self.content
                && let Some(diff) = live.shown_diff()
            {
                let lines_above = live.settings.lines_above_edit;
                diff.update(cx, |diff, cx| {
                    diff.set_file_collapsed(position.path(), false, cx);
                    jump_to_line(diff, &position, lines_above, cx);
                });
            }
            self.peek = None;
        } else {
            let place = Place {
                path: position.path().to_string(),
                line: position.line(),
            };
            self.peek = Some(Peek::at(&live.root, &place, cx));
        }
        self.pause_following(cx);
        cx.notify();
    }

    pub(super) fn show_change(&mut self, path: &str, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        self.show_all_changes(cx);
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

    /// Goes to the code of a comment, also when it is not among the changes any more.
    pub(super) fn show_comment(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(position) = self.comments.read(cx).find_line(id) {
            self.show_line(position, cx);
        }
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
            let top = |diff: &Entity<DiffState>| diff.read(cx).top_visible_line(DiffSide::Modified);
            return Some(match &live.page {
                Page::Overview => Spot::Overview,
                Page::Group(shown) => {
                    let first_file = live.groups[shown.number].paths[0].clone();
                    Spot::Group(first_file, top(&shown.diff))
                }
                Page::AllChanges => Spot::Changes(top(&live.diff)),
            });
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
        match &spot {
            Spot::Overview => self.show_page(Page::Overview, cx),
            Spot::Changes(_) => self.show_all_changes(cx),
            Spot::Group(first_file, _) => {
                let Content::Changes(live) = &self.content else {
                    return;
                };
                // An edit can have taken the file away.
                match live.group_of(first_file) {
                    Some(number) => self.open_group(number, cx),
                    None => self.show_page(Page::Overview, cx),
                }
            }
            Spot::File(_) => {}
        }
        let Content::Changes(live) = &self.content else {
            return;
        };
        self.peek = match spot {
            Spot::File(place) => Some(Peek::at(&live.root, &place, cx)),
            Spot::Overview => None,
            Spot::Changes(top) | Spot::Group(_, top) => {
                match (top, live.shown_diff()) {
                    (Some(line), Some(diff)) => {
                        diff.update(cx, |diff, cx| diff.scroll_to_line(line, cx));
                    }
                    (None, Some(diff)) => scroll_to_top(diff, cx),
                    (_, None) => {}
                }
                None
            }
        };
        self.pause_following(cx);
        cx.notify();
    }
}
