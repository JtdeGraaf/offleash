use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::diff::{DiffLinePosition, DiffSide, DiffState, DiffTextPosition};
use gpui_kit::{App, Context, Entity};
use offleash_core::editor::open_in_editor;
use offleash_core::index::Place;
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::peek::{FoundPlace, Peek, PeekContent, WayToOpen, position_of};
use crate::review::groups::Page;
use crate::review::live::{jump_to_line, scroll_to_top};
use crate::review::{Content, Review, ShownPlace};

/// A place in the code to come back to.
pub(super) struct Spot {
    page: PageSpot,
    /// What a link led to, and the line it was opened under.
    opened: Option<(OpenedSpot, Option<DiffLinePosition>)>,
}

enum OpenedSpot {
    Code(Place),
    Choice(Rc<[FoundPlace]>, WayToOpen),
}

/// The page moved up to show what opened under a line.
pub(super) struct MadeRoom {
    pub(super) line: DiffLinePosition,
    pub(super) top_before: Option<DiffLinePosition>,
}

/// Where a page was scrolled to is null at the very top.
enum PageSpot {
    Overview,
    AllChanges(Option<DiffLinePosition>),
    /// A group by its files, because its number can change with every edit.
    Group(Vec<String>, Option<DiffLinePosition>),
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
        let new_line = live.new_line_since_review(&position).or_else(|| {
            let change = live.find_change(&path)?;
            change.new_line_of(position.line())
        });
        match new_line {
            Some(line) => DiffLinePosition::new(path, DiffSide::Modified, line),
            None => position,
        }
    }

    /// Underlines the names in the line under the pointer that lead somewhere, and lights up the one that a click opens.
    pub(super) fn point_at(&mut self, position: Option<&DiffTextPosition>, cx: &mut Context<Self>) {
        let line = position.map(|position| position.position());
        if self.hovered_links.as_ref().map(|(line, _)| line) != line {
            self.hovered_links = line.map(|line| (line.clone(), self.find_links(line)));
            cx.notify();
        }
        let link = position.and_then(|position| self.find_link(position));
        if self.link != link {
            self.link = link;
            cx.notify();
        }
    }

    pub(super) fn open_peek(&mut self, peek: Peek) {
        self.close_peek();
        self.peek = Some(peek);
    }

    /// Also forgets the commits that are still being looked up, or they would open over what comes next.
    pub(super) fn close_peek(&mut self) {
        self.peek = None;
        self.finding_origin = None;
    }

    /// Goes back to where the page was before it moved up for what was open, unless the reader went on.
    pub(super) fn close_opened(&mut self, cx: &mut Context<Self>) {
        self.close_peek();
        cx.notify();
        let Some(MadeRoom { line, top_before }) = self.made_room.take() else {
            return;
        };
        let Content::Changes(live) = &self.content else {
            return;
        };
        let Some(diff) = live.shown_diff() else {
            return;
        };
        let lines_above = live.settings.lines_above_edit;
        diff.update(cx, |diff, cx| {
            let is_still_there = diff.top_visible_line(line.side()).is_some_and(|top| {
                let above = line.line().saturating_sub(lines_above).max(1);
                top.path() == line.path() && (above..=line.line()).contains(&top.line())
            });
            if let Some(top) = top_before.filter(|_| is_still_there) {
                diff.scroll_to_line(top, cx);
            }
        });
    }

    /// Opens the line the reader is at in their own editor. Without a path that is in the file at the top.
    pub(super) fn open_in_editor(&mut self, path: Option<&str>, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let Some(diff) = live.shown_diff().map(|diff| diff.read(cx)) else {
            return;
        };
        let is_in_file = |line: &DiffLinePosition| path.is_none_or(|path| line.path() == path);
        let line = self
            .shown_change(diff)
            .cloned()
            .map(|line| self.as_new_line(line))
            .filter(is_in_file)
            .or_else(|| diff.top_visible_line(DiffSide::Modified).filter(is_in_file));
        let place = line.map(|line| (line.path().to_string(), line.line()));
        let Some((path, line)) = place.or_else(|| Some((path?.to_owned(), 1))) else {
            return;
        };
        let file = live.root.join(path);
        if let Err(error) = open_in_editor(&live.settings.editor, &file, line) {
            let text = t!("review.not_opened", reason = error.text()).to_string();
            self.notice = Some(text.into());
            cx.notify();
        }
    }

    fn find_links(&self, line: &DiffLinePosition) -> Vec<Range<usize>> {
        match &self.content {
            // The index knows the code as it is now, not the removed lines.
            Content::Changes(live) if line.side() == DiffSide::Modified => {
                live.index.find_links(line.path(), line.line()).collect()
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn find_link(
        &self,
        position: &DiffTextPosition,
    ) -> Option<(DiffLinePosition, Range<usize>)> {
        let line = position.position();
        let links = match &self.hovered_links {
            Some((hovered, links)) if hovered == line => links.clone(),
            _ => self.find_links(line),
        };
        let columns = links
            .into_iter()
            .find(|columns| columns.contains(&position.offset()))?;
        Some((line.clone(), columns))
    }

    /// Opens what a name leads to. Null `under` when there is no line to show it under.
    pub(super) fn follow_link(
        &mut self,
        position: &DiffTextPosition,
        way: WayToOpen,
        under: Option<DiffLinePosition>,
        cx: &mut Context<Self>,
    ) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let line = position.position();
        let places = live
            .index
            .follow_link(line.path(), line.line(), position.offset());
        let content = match places.as_slice() {
            [] => PeekContent::Message(t!("review.no_usages").to_string().into()),
            [place] => {
                self.open_place(place, way, under, cx);
                return;
            }
            _ => PeekContent::choice(&live.source, places, way),
        };
        self.open_peek(Peek { content, under });
        self.pause_following(cx);
        cx.notify();
    }

    pub(super) fn open_place(
        &mut self,
        place: &Place,
        way: WayToOpen,
        under: Option<DiffLinePosition>,
        cx: &mut Context<Self>,
    ) {
        match way {
            WayToOpen::Inline => self.open_code(place, under, cx),
            WayToOpen::GoThere => self.show_line(position_of(place), cx),
        }
    }

    fn open_code(
        &mut self,
        place: &Place,
        under: Option<DiffLinePosition>,
        cx: &mut Context<Self>,
    ) {
        self.remember_spot(cx);
        let Content::Changes(live) = &self.content else {
            return;
        };
        let content = PeekContent::at(&live.source, place, live.settings.lines_above_edit, cx);
        self.open_peek(Peek { content, under });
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
                // What is new since a review doesn't have the old lines of the base.
                if position.side() == DiffSide::Original
                    && let Content::Changes(live) = &self.content
                    && live.since_review_on_page(position.path()).is_some()
                {
                    self.show_whole_change(position.path(), true, cx);
                }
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
            self.close_peek();
        } else {
            let place = Place {
                path: position.path().to_string(),
                line: position.line(),
            };
            let lines_above = live.settings.lines_above_edit;
            let content = PeekContent::at(&live.source, &place, lines_above, cx);
            self.open_peek(Peek {
                content,
                under: None,
            });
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
        self.close_peek();
        self.pause_following(cx);
        cx.notify();
    }

    pub(super) fn open_file(&mut self, path: &str, cx: &mut Context<Self>) {
        let place = Place {
            path: path.to_owned(),
            line: 1,
        };
        self.open_code(&place, None, cx);
    }

    /// Goes to the code of a comment, also when it is not among the changes any more.
    pub(super) fn show_comment(&mut self, id: i64, cx: &mut Context<Self>) {
        let comments = self.comments.read(cx);
        let Some(comment) = comments.find(id) else {
            return;
        };
        if comments.is_about_shown_code(comment) {
            if let Some(position) = comments.find_line(id) {
                self.show_line(position, cx);
            }
            return;
        }
        let place = ShownPlace {
            path: comment.place.path.clone(),
            line: Some(comment.place.line),
        };
        let branch = comment.branch.clone();
        if comments.is_writing(cx) {
            self.ask_to_save(cx);
        } else {
            self.choose_branch(branch, Some(place), cx);
        }
    }

    pub(super) fn remember_spot(&mut self, cx: &App) {
        if let Some(spot) = self.current_spot(cx) {
            self.history.leave(spot);
        }
    }

    fn current_spot(&self, cx: &App) -> Option<Spot> {
        let Content::Changes(live) = &self.content else {
            return None;
        };
        let top = |diff: &Entity<DiffState>| diff.read(cx).top_visible_line(DiffSide::Modified);
        let page = match &live.page {
            Page::Overview => PageSpot::Overview,
            Page::Group(shown) => {
                let paths = live.groups[shown.number].paths.clone();
                PageSpot::Group(paths, top(&shown.diff))
            }
            Page::AllChanges => PageSpot::AllChanges(top(&live.diff)),
        };
        let opened = self.peek.as_ref().and_then(|peek| {
            let opened = match &peek.content {
                PeekContent::File(file) => OpenedSpot::Code(Place {
                    path: file.read(cx).files().first()?.path().to_string(),
                    line: top(file).map_or(1, |top| top.line()),
                }),
                PeekContent::Choice(places, way) => OpenedSpot::Choice(places.clone(), *way),
                PeekContent::Message(_) | PeekContent::Commits(_) => return None,
            };
            Some((opened, peek.under.clone()))
        });
        Some(Spot { page, opened })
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

    fn return_to(&mut self, spot: Spot, cx: &mut Context<Self>) {
        let top = match spot.page {
            PageSpot::Overview => {
                self.show_page(Page::Overview, cx);
                None
            }
            PageSpot::AllChanges(top) => {
                self.show_all_changes(cx);
                top
            }
            PageSpot::Group(paths, top) => {
                let Content::Changes(live) = &self.content else {
                    return;
                };
                // An edit can have taken them all away.
                match live.find_group(&paths) {
                    Some(number) => self.open_group(number, cx),
                    None => self.show_page(Page::Overview, cx),
                }
                top
            }
        };
        let Content::Changes(live) = &self.content else {
            return;
        };
        if let Some(diff) = live.shown_diff() {
            match top {
                Some(line) => diff.update(cx, |diff, cx| diff.scroll_to_line(line, cx)),
                None => scroll_to_top(diff, cx),
            }
        }
        let opened = spot.opened.map(|(opened, under)| Peek {
            content: match opened {
                OpenedSpot::Code(place) => PeekContent::at(&live.source, &place, 0, cx),
                OpenedSpot::Choice(places, way) => PeekContent::Choice(places, way),
            },
            under,
        });
        match opened {
            Some(peek) => self.open_peek(peek),
            None => self.close_peek(),
        }
        self.pause_following(cx);
        cx.notify();
    }
}
