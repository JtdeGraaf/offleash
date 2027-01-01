use std::ops::Range;

use gpui_kit::component::diff::{DiffLinePosition, DiffSide, DiffState, DiffTextPosition};
use gpui_kit::{App, Context, Entity};
use offleash_core::comments::AnswerOrder;
use offleash_core::editor::open_in_editor;
use offleash_core::index::Place;
use offleash_core::look::Source;
use offleash_core::settings::SettingsFile;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::comments::ShownAbout;
use crate::error_text::ErrorText as _;
use crate::jump::jump_to_line;
use crate::peek::{Peek, PeekContent, PlaceChoice, ReadCode, WayToOpen, position_of};
use crate::review::ShownPlace;
use crate::review::groups::Page;
use crate::review::live::scroll_to_top;
use crate::review::loaded::{LoadedEvent, LoadedReview};
use crate::side_panel::PanelEvent;

/// A place in the code to come back to.
pub(super) struct Spot {
    page: PageSpot,
    /// What a link led to, and the line it was opened under.
    opened: Option<(OpenedSpot, Option<DiffLinePosition>)>,
}

enum OpenedSpot {
    Code(Place),
    Choice(PlaceChoice),
}

/// The page moved up to show what opened under a line.
pub(super) struct MadeRoom {
    pub(super) line: DiffLinePosition,
    pub(super) top_before: Option<DiffLinePosition>,
}

/// Where a page was scrolled to is null at the very top.
enum PageSpot {
    PullRequest,
    Overview,
    WebPages,
    AllChanges(Option<DiffLinePosition>),
    SinceComments(Option<DiffLinePosition>),
    /// A group by its files, because its number can change with every edit.
    Group(Vec<String>, Option<DiffLinePosition>),
}

impl LoadedReview {
    /// Goes to a line, or to the changes in a file.
    pub(super) fn show_place(&mut self, place: ShownPlace, cx: &mut Context<Self>) {
        self.is_following = false;
        if place.line.is_none() && self.live.files.contains_key(&place.path) {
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
        let live = &self.live;
        if position.side() == DiffSide::Modified {
            return position;
        }
        let path = position.path().clone();
        let new_line = live.new_line_of_only_new(&position).or_else(|| {
            let change = live.find_shown_change(&path)?;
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

    /// Also forgets what is still being read, or it would open over what comes next.
    pub(super) fn close_peek(&mut self) {
        self.peek = None;
        self.opening = None;
    }

    /// What is open now stays until the code is read.
    pub(super) fn read_and_open(
        &mut self,
        read: impl FnOnce(&Source) -> ReadCode + Send + 'static,
        lines_above: usize,
        under: Option<DiffLinePosition>,
        cx: &mut Context<Self>,
    ) {
        let source = self.live.source.clone();
        let reading = run_in_background(cx, move || read(&source));
        self.opening = Some(cx.spawn(async move |review, cx| {
            let read = reading.await;
            let _ = review.update(cx, |review, cx| {
                let content = PeekContent::show(read, lines_above, cx);
                review.open_peek(Peek { content, under });
                cx.notify();
            });
        }));
    }

    /// Shows an opened file as it is after an edit.
    pub(super) fn refresh_peek(&mut self, cx: &mut Context<Self>) {
        let Some(Peek {
            content: PeekContent::File(shown),
            ..
        }) = &self.peek
        else {
            return;
        };
        let shown = shown.clone();
        let place = Place {
            path: shown.read(cx).files()[0].path().to_string(),
            line: 1,
        };
        let source = self.live.source.clone();
        let reading = run_in_background(cx, move || ReadCode::at(&source, &place));
        self.refreshing_peek = Some(cx.spawn(async move |review, cx| {
            let read = reading.await;
            let _ = review.update(cx, |review, cx| {
                // Something else can be open by now.
                if let Some(peek) = &mut review.peek
                    && matches!(&peek.content, PeekContent::File(file) if *file == shown)
                {
                    peek.content.refresh(read, cx);
                    cx.notify();
                }
            });
        }));
    }

    /// Goes back to where the page was before it moved up for what was open, unless the reader went on.
    pub(super) fn close_opened(&mut self, cx: &mut Context<Self>) {
        self.close_peek();
        cx.notify();
        let Some(MadeRoom { line, top_before }) = self.made_room.take() else {
            return;
        };
        let live = &self.live;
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
        let live = &self.live;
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
        let file = live.source.root.join(path);
        let settings = SettingsFile::in_folder(&live.source.data_folder);
        let opening = run_in_background(cx, move || {
            // The user can have chosen another one since the review opened.
            open_in_editor(&settings.read_or_defaults().editor, &file, line)
        });
        cx.spawn(async move |review, cx| {
            if let Err(error) = opening.await {
                let text = t!("review.not_opened", reason = error.text()).to_string();
                let _ = review.update(cx, |review, cx| review.notify_about(text, cx));
            }
        })
        .detach();
    }

    fn find_links(&self, line: &DiffLinePosition) -> Vec<Range<usize>> {
        // The index knows the code as it is now, not the removed lines.
        if line.side() == DiffSide::Original {
            return Vec::new();
        }
        let links = self.live.index.find_links(line.path(), line.line());
        links.collect()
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
        let live = &self.live;
        let line = position.position();
        let target = live
            .index
            .follow_link(line.path(), line.line(), position.offset());
        match target.places.as_slice() {
            [] => {
                let content = PeekContent::Message(t!("review.no_usages").to_string().into());
                self.open_peek(Peek { content, under });
            }
            [place] if !target.is_guess => {
                self.open_place(place, way, under, cx);
                return;
            }
            _ => {
                let read = move |source: &Source| ReadCode::choice(source, target, way);
                self.read_and_open(read, 0, under, cx);
            }
        }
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
        let place = place.clone();
        let lines_above = self.live.settings.lines_above_edit;
        self.read_and_open(
            move |source| ReadCode::at(source, &place),
            lines_above,
            under,
            cx,
        );
        self.pause_following(cx);
        cx.notify();
    }

    /// Goes to a line between all changes when they are on screen, or else in its group. Code that is not among the
    /// changes opens below them.
    pub(super) fn show_line(&mut self, position: DiffLinePosition, cx: &mut Context<Self>) {
        self.large = None;
        self.remember_spot(cx);
        let live = &self.live;
        let position = live.as_shown_line(&position);
        if let Page::SinceComments(diff) = &live.page
            && diff.read(cx).has_line(&position)
        {
            let lines_above = live.settings.lines_above_edit;
            diff.clone().update(cx, |diff, cx| {
                diff.set_file_collapsed(position.path(), false, cx);
                jump_to_line(diff, &position, lines_above, cx);
            });
            self.close_peek();
            cx.notify();
            return;
        }
        let group = live.group_of(position.path());
        let shows_all = matches!(live.page, Page::AllChanges);
        if live.diff.read(cx).has_line(&position) && (shows_all || group.is_some()) {
            if let Some(number) = group.filter(|_| !shows_all) {
                self.open_group(number, cx);
                // What is new since a review doesn't have the old lines of the base.
                if position.side() == DiffSide::Original
                    && self.live.only_new_on_page(position.path()).is_some()
                {
                    self.show_whole_change(position.path(), true, cx);
                }
            }
            self.tell_file(Some(position.path()), cx);
            if let Some(diff) = self.live.shown_diff() {
                let lines_above = self.live.settings.lines_above_edit;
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
            self.read_and_open(
                move |source| ReadCode::at(source, &place),
                lines_above,
                None,
                cx,
            );
        }
        self.pause_following(cx);
        cx.notify();
    }

    pub(super) fn show_change(&mut self, path: &str, cx: &mut Context<Self>) {
        self.remember_spot(cx);
        self.show_all_changes(cx);
        self.live.diff.update(cx, |diff, cx| {
            diff.set_file_collapsed(path, false, cx);
            diff.scroll_to_file(path, cx);
        });
        self.tell_file(Some(path), cx);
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
        self.seen_answer = Some(AnswerOrder::of(comment));
        // What was asked about another comment is shown with that.
        let asked_about = comment.asks_about.and_then(|about| comments.find(about));
        let comment = asked_about.unwrap_or(comment);
        let id = comment.id;
        if comments.is_about_shown_code(comment) {
            match comments.find_about(id) {
                Some(ShownAbout::Everything) => self.show_overview(cx),
                Some(ShownAbout::Page(place)) => {
                    self.wants_web_page = Some(place.clone());
                    self.show_web_pages(cx);
                }
                Some(ShownAbout::File(path)) => {
                    let path = path.to_string();
                    self.show_place(ShownPlace { path, line: None }, cx);
                }
                Some(ShownAbout::Line(line)) => self.show_line(line.position, cx),
                None => {}
            }
            return;
        }
        let about = &comment.about;
        let place = about.path().map(|path| ShownPlace {
            path: path.to_owned(),
            line: about.lines().map(|place| place.line),
        });
        let branch = comment.branch.clone();
        if comments.is_writing(cx) {
            self.comments
                .update(cx, |comments, cx| comments.ask_to_save(cx));
        } else {
            cx.emit(LoadedEvent::BranchChosen(branch, place));
        }
    }

    /// False when there is none after the last one the reader went to.
    pub(super) fn go_to_next_answer(&mut self, cx: &mut Context<Self>) -> bool {
        let next = self.comments.read(cx).find_next_answer(self.seen_answer);
        if let Some(id) = next {
            self.show_comment(id, cx);
        }
        next.is_some()
    }

    /// False when there is no other one than the last the reader went to.
    pub(super) fn go_to_first_answer(&mut self, cx: &mut Context<Self>) -> bool {
        let last = self.seen_answer.take();
        let is_other = self.go_to_next_answer(cx) && self.seen_answer != last;
        self.seen_answer = self.seen_answer.or(last);
        is_other
    }

    /// The comments of a review that was just opened are read a moment later than its code.
    pub(super) fn go_to_wanted_comment(&mut self, cx: &mut Context<Self>) {
        let comments = self.comments.read(cx);
        let read = self
            .wants_comment
            .take_if(|id| comments.find(*id).is_some());
        if let Some(id) = read {
            self.show_comment(id, cx);
        }
    }

    /// Someone else's review starts at the page of the pull request, unless the reader is somewhere already.
    pub(super) fn start_at_pull_request(&mut self, cx: &mut Context<Self>) {
        let starts = self
            .pull_request_page
            .update(cx, |page, cx| page.take_start(cx));
        let is_at_start = matches!(self.live.page, Page::Overview) && !self.history.has_back();
        if starts && is_at_start {
            self.show_page(Page::PullRequest, cx);
        }
    }

    /// False when the page of the pull request asked nothing.
    pub(super) fn close_question(&self, cx: &mut Context<Self>) -> bool {
        self.pull_request_page
            .update(cx, |page, cx| page.close_question(cx))
    }

    pub(super) fn show_said_in(&mut self, path: &str, cx: &mut Context<Self>) {
        self.pull_request_page
            .update(cx, |page, cx| page.go_to_said(path, cx));
        self.show_pull_request(cx);
    }

    /// What others said stays on its own page, so only the code opens.
    pub(super) fn show_code_of_discussion(&mut self, link: &str, cx: &mut Context<Self>) {
        let mut shown = self.comments.read(cx).discussions().iter();
        let Some(chosen) = shown.find(|one| one.discussion.link() == link) else {
            return;
        };
        let (position, path) = (chosen.position().cloned(), chosen.path().map(str::to_owned));
        if let Some(position) = position {
            self.show_line(position, cx);
        } else if let Some(path) = path {
            self.show_place(ShownPlace { path, line: None }, cx);
        }
    }

    pub(super) fn remember_spot(&mut self, cx: &App) {
        if let Some(spot) = self.current_spot(cx) {
            self.history.leave(spot);
        }
    }

    fn current_spot(&self, cx: &App) -> Option<Spot> {
        let live = &self.live;
        let top = |diff: &Entity<DiffState>| diff.read(cx).top_visible_line(DiffSide::Modified);
        let page = match &live.page {
            Page::PullRequest => PageSpot::PullRequest,
            Page::Overview => PageSpot::Overview,
            Page::WebPages => PageSpot::WebPages,
            Page::Group(shown) => {
                let paths = live.groups[shown.number].paths.clone();
                PageSpot::Group(paths, top(&shown.diff))
            }
            Page::AllChanges => PageSpot::AllChanges(top(&live.diff)),
            Page::SinceComments(diff) => PageSpot::SinceComments(top(diff)),
        };
        let opened = self.peek.as_ref().and_then(|peek| {
            let opened = match &peek.content {
                PeekContent::File(file) => OpenedSpot::Code(Place {
                    path: file.read(cx).files().first()?.path().to_string(),
                    line: top(file).map_or(1, |top| top.line()),
                }),
                PeekContent::Choice(choice) => OpenedSpot::Choice(choice.clone()),
                PeekContent::Message(_) | PeekContent::Commits(_) => return None,
            };
            Some((opened, peek.under.clone()))
        });
        Some(Spot { page, opened })
    }

    pub(super) fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(before) = self.review_before().cloned() {
            self.others.came_from = None;
            before.update(cx, |_, cx| cx.emit(PanelEvent::ReturnWanted));
            return;
        }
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
            PageSpot::PullRequest => {
                self.show_page(Page::PullRequest, cx);
                None
            }
            PageSpot::Overview => {
                self.show_page(Page::Overview, cx);
                None
            }
            PageSpot::WebPages => {
                self.show_page(Page::WebPages, cx);
                None
            }
            PageSpot::AllChanges(top) => {
                self.show_all_changes(cx);
                top
            }
            PageSpot::SinceComments(top) => {
                self.open_since_comments(cx);
                top
            }
            PageSpot::Group(paths, top) => {
                let live = &self.live;
                // An edit can have taken them all away.
                match live.find_group(&paths) {
                    Some(number) => self.open_group(number, cx),
                    None => self.show_page(Page::Overview, cx),
                }
                top
            }
        };
        let live = &self.live;
        if let Some(diff) = live.shown_diff() {
            match top {
                Some(line) => diff.update(cx, |diff, cx| diff.scroll_to_line(line, cx)),
                None => scroll_to_top(diff, cx),
            }
        }
        self.close_peek();
        match spot.opened {
            Some((OpenedSpot::Code(place), under)) => {
                self.read_and_open(move |source| ReadCode::at(source, &place), 0, under, cx);
            }
            Some((OpenedSpot::Choice(choice), under)) => self.open_peek(Peek {
                content: PeekContent::Choice(choice),
                under,
            }),
            None => {}
        }
        self.pause_following(cx);
        cx.notify();
    }
}
