use std::collections::HashSet;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{
    Diff, DiffAnnotation, DiffDecoration, DiffFileStatus, DiffHunkSeparator, DiffLinePosition,
    DiffLineRange, DiffSide, DiffSpanHighlight, DiffState,
};
use gpui_kit::component::label::Label;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, Context, CursorStyle, Div, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, KeyBinding, MouseButton, MouseDownEvent,
    NavigationDirection, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Window, actions, div, px,
    transparent_black,
};
use offleash_core::index::Place;
use rust_i18n::t;

use crate::comments::{BetweenCode, Comments};
use crate::jump::Step;
use crate::jump::jump_to_line;
use crate::notes::ReviewNotes;
use crate::notice::{show_closable_notice, show_notice};
use crate::peek::{Peek, PeekContent, PlaceChoice, WayToOpen, position_of};
use crate::review::conversation::{count_said_in_files, show_way_to_said};
use crate::review::groups::Page;
use crate::review::linked_text::show_linked_text;
use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;
use crate::review::marks::show_marks;
use crate::review::moved::mark_ways_to_moved;
use crate::review::navigation::MadeRoom;
use crate::review::past::{show_commits, show_missing};
use crate::reviewed_mark::{Mark, show_reviewed_mark_with_text};

actions!(
    review,
    [
        GoBack,
        GoForward,
        NextGroup,
        PreviousGroup,
        NextChange,
        PreviousChange,
        FindInCode,
        FindInAllFiles,
        NextHit,
        PreviousHit,
        CloseOpened,
        FinishGroup,
        FinishFile,
        UndoFinish,
        CommentOnChange,
        TakePicture,
        OpenInEditor
    ]
);

pub(super) const KEY_CONTEXT: &str = "Review";
/// What Windows takes for a double click, unless the user chose another time.
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(500);

/// Which code a link is in.
#[derive(Clone, Copy)]
enum LinkIn {
    Changes,
    Peek,
}

pub fn bind_keys(cx: &mut App) {
    crate::web_pages::bind_keys(cx);
    crate::live_file::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("alt-left", GoBack, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-right", GoForward, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-down", NextGroup, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-up", PreviousGroup, Some(KEY_CONTEXT)),
        KeyBinding::new("f7", NextChange, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-f7", PreviousChange, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-f", FindInCode, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-f", FindInAllFiles, Some(KEY_CONTEXT)),
        KeyBinding::new("f3", NextHit, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-f3", PreviousHit, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", CloseOpened, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-enter", FinishGroup, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-alt-enter", FinishFile, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-z", UndoFinish, Some(KEY_CONTEXT)),
        KeyBinding::new("f4", OpenInEditor, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-c", CommentOnChange, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-s", TakePicture, Some(KEY_CONTEXT)),
    ]);
}

impl Render for LoadedReview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_typing_text(window, cx) {
            // Only after drawing it is known whether the text field is on screen.
            cx.defer_in(window, Self::leave_hidden_draft);
        }
        self.update_search(cx);
        if let Some(place) = self.wants_web_page.take() {
            cx.defer_in(window, move |review, window, cx| {
                let pages = review.pages.clone();
                pages.update(cx, |pages, cx| pages.show_place(&place, window, cx));
            });
        }
        if let Some(comment) = self.wants_note_form.take() {
            self.notes
                .update(cx, |notes, cx| notes.edit_by_hand(comment, window, cx));
        }
        if std::mem::take(&mut self.wants_comment_list) {
            self.list_comments(window, cx);
        }
        if std::mem::take(&mut self.wants_focus_on_draft) {
            self.comments
                .update(cx, |comments, cx| comments.focus_draft(window, cx));
        }
        if let Some(step) = self.others.wants_stop.take() {
            self.stop_at_end(step, window, cx);
        }
        if std::mem::take(&mut self.wants_focus_on_code) {
            match self.live.shown_diff() {
                Some(diff) => diff.focus_handle(cx).focus(window, cx),
                None => self.focus.focus(window, cx),
            }
        }
        let loose_draft = self.has_loose_draft(cx).then(|| {
            self.comments
                .update(cx, |comments, cx| comments.show_loose_draft(cx))
        });
        let comments = self.comments.read(cx);
        let unsaved = comments
            .has_tried_to_leave()
            .then(|| SharedString::from(t!("review.not_saved_yet").to_string()));
        let conflicts = self.live.tell_conflicts();
        let passing = self.not_refreshed.iter().chain(comments.problem());
        let passing = passing
            .chain(&conflicts)
            .chain(&unsaved)
            .map(|text| show_notice(text, cx));
        let close = cx.listener(|review, _, _, cx| {
            review.notice = None;
            cx.notify();
        });
        let notice = self.notice.as_ref();
        let notice = notice.map(|text| show_closable_notice("close-notice", text, cx, close));
        let notices: Vec<Div> = notice.into_iter().chain(passing).collect();
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(notices)
            .children(loose_draft.flatten())
            .child(div().flex_1().min_h_0().child(self.show_panels(window, cx)))
    }
}

const OPENED_CODE: &str = "opened code";

/// A narrower list has no room for names.
const NARROWEST_PANEL: f32 = 240.;

impl LoadedReview {
    /// Between the code, for a comment or a note.
    fn is_typing_text(&self, window: &Window, cx: &App) -> bool {
        self.comments.read(cx).is_typing(window, cx) || self.notes.read(cx).is_typing(window, cx)
    }

    /// Keys go nowhere while the focus is on a text field that scrolled out of sight.
    fn leave_hidden_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_typing_text(window, cx) && !self.focus.contains_focused(window, cx) {
            self.wants_focus_on_code = true;
            cx.notify();
        }
    }

    /// What the keys do.
    pub(super) fn with_keys(page: Div, cx: &Context<Self>) -> Div {
        page.on_action(cx.listener(|review, _: &FindInAllFiles, window, cx| {
            review.open_search(true, window, cx);
            review.search_all_files(cx);
        }))
        .on_action(cx.listener(|review, _: &FindInCode, window, cx| {
            review.open_search(false, window, cx);
        }))
        .on_action(cx.listener(|review, _: &NextHit, window, cx| {
            review.go_to_hit(Step::Next, window, cx);
        }))
        .on_action(cx.listener(|review, _: &PreviousHit, window, cx| {
            review.go_to_hit(Step::Previous, window, cx);
        }))
        .on_action(cx.listener(|review, _: &CloseOpened, window, cx| {
            if review.is_typing_search(window, cx) {
                review.close_search(cx);
                return;
            }
            // Escape is for the comment first. It can be about the picture that is large.
            if review.is_typing_text(window, cx) {
                cx.propagate();
            } else if review.close_large(cx) {
                // One thing at a time.
            } else if review.peek.is_some() {
                review.close_opened(cx);
            } else if review.search.is_some() {
                review.close_search(cx);
            } else {
                cx.propagate();
            }
        }))
        .on_action(cx.listener(|review, _: &GoBack, _, cx| review.go_back(cx)))
        .on_action(cx.listener(|review, _: &GoForward, _, cx| review.go_forward(cx)))
        .on_action(cx.listener(|review, _: &NextGroup, _, cx| review.show_next_group(cx)))
        .on_action(cx.listener(|review, _: &PreviousGroup, _, cx| review.show_previous_group(cx)))
        .on_action(cx.listener(|review, _: &FinishGroup, window, cx| {
            review.finish_group(window, cx);
        }))
        .on_action(cx.listener(|review, _: &FinishFile, window, cx| {
            review.finish_file(window, cx);
        }))
        .on_action(cx.listener(|review, _: &UndoFinish, window, cx| {
            // A text field without anything left to undo passes the key on.
            if !window.has_focused_input(cx) {
                review.undo_finish(cx);
            }
        }))
        .on_action(cx.listener(|review, _: &CommentOnChange, window, cx| {
            review.comment_on_change(window, cx);
        }))
        .on_action(cx.listener(|review, _: &TakePicture, window, cx| {
            let pages = review.pages.clone();
            pages.update(cx, |pages, cx| pages.take_picture(window, cx));
        }))
        .on_action(cx.listener(|review, _: &OpenInEditor, _, cx| {
            // The code of a branch in git is not in a file.
            if review.is_live() {
                review.open_in_editor(None, cx);
            }
        }))
        .on_action(cx.listener(|review, _: &NextChange, window, cx| {
            review.step(Step::Next, window, cx);
        }))
        .on_action(cx.listener(|review, _: &PreviousChange, window, cx| {
            review.step(Step::Previous, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Navigate(NavigationDirection::Back),
            cx.listener(|review, _, _, cx| review.go_back(cx)),
        )
        .on_mouse_down(
            MouseButton::Navigate(NavigationDirection::Forward),
            cx.listener(|review, _, _, cx| review.go_forward(cx)),
        )
    }

    /// Whether text is being written for a line that is gone, or that is not on this page while the reader leaves.
    fn has_loose_draft(&self, cx: &App) -> bool {
        let live = &self.live;
        let comments = self.comments.read(cx);
        let Some(about) = comments.draft_about() else {
            return false;
        };
        let Some(path) = about.path() else {
            // Without changes there is no start page.
            return !matches!(live.page, Page::Overview) || live.changes.files().is_empty();
        };
        // It would be under what the user tries.
        if self.is_trying() {
            return true;
        }
        let is_on_page = live.shown_diff().is_some_and(|diff| {
            let diff = diff.read(cx);
            let mut files = diff.files().iter();
            files.any(|file| file.path() == path) && !diff.is_file_collapsed(path)
        });
        let is_gone = !live.files.contains_key(path.as_str());
        !is_on_page && (is_gone || comments.has_tried_to_leave())
    }

    fn show_code(&self, state: &Entity<DiffState>, link_in: LinkIn, cx: &Context<Self>) -> Diff {
        let review = cx.entity();
        let clicked_review = review.clone();
        // Quieter than the one under the pointer: only a line, in the colour the name has already.
        let hovered_links = self.hovered_links.iter().flat_map(|(line, links)| {
            links.iter().map(|columns| {
                DiffSpanHighlight::new(line.clone(), columns.clone())
                    .with_underline()
                    .with_background(transparent_black())
            })
        });
        let link = self.link.iter().map(|(line, columns)| {
            DiffSpanHighlight::new(line.clone(), columns.clone())
                .with_underline()
                .with_foreground(cx.theme().link)
                .with_background(transparent_black())
        });
        let hits = self.mark_hits(state, cx);
        Diff::new(state)
            .size_full()
            // Git's own `@@` lines say nothing now the code around a change can be unfolded.
            .hunk_separator(DiffHunkSeparator::Simple)
            .span_highlights(hits.into_iter().chain(hovered_links).chain(link))
            .when(self.link.is_some(), |diff| {
                diff.text_cursor(CursorStyle::PointingHand)
            })
            .on_text_hover(move |position, _, _, cx| {
                review.update(cx, |review, cx| review.point_at(position, cx));
            })
            .on_text_click(move |position, click, window, cx| {
                // Such as a variable, or a call into a library.
                if clicked_review.read(cx).find_link(position).is_none() {
                    return false;
                }
                // The second click of a double click is there to select the word.
                if click.click_count() > 1 {
                    return true;
                }
                let way = if click.modifiers().secondary(cx) {
                    WayToOpen::GoThere
                } else {
                    WayToOpen::Inline
                };
                let room = window.viewport_size().height - click.position().y;
                clicked_review.update(cx, |review, cx| match link_in {
                    LinkIn::Changes => {
                        review.follow_link(position, way, Some(position.position().clone()), cx);
                        review.make_room_later(position.position().clone(), room, cx);
                    }
                    LinkIn::Peek => {
                        let under = review.peek.as_ref().and_then(|peek| peek.under.clone());
                        review.follow_link(position, way, under, cx);
                    }
                });
                true
            })
    }

    /// After a double click could have happened, or its second click would be on another line.
    fn make_room_later(&self, line: DiffLinePosition, room: Pixels, cx: &mut Context<Self>) {
        cx.spawn(async move |review, cx| {
            cx.background_executor().timer(DOUBLE_CLICK_TIME).await;
            let _ = review.update(cx, |review, cx| {
                let under = review.peek.as_ref().and_then(|peek| peek.under.as_ref());
                if under == Some(&line) {
                    review.make_room_for_code(&line, room, cx);
                }
            });
        })
        .detach();
    }

    fn make_room_for_code(
        &mut self,
        line: &DiffLinePosition,
        room: Pixels,
        cx: &mut Context<Self>,
    ) {
        let needed = px(self.live.settings.opened_code_height as f32);
        self.make_room(line, room, needed, cx);
    }

    /// Moves a line up when what opened under it would fall off the screen.
    pub(super) fn make_room(
        &mut self,
        line: &DiffLinePosition,
        room: Pixels,
        needed: Pixels,
        cx: &mut Context<Self>,
    ) {
        let Some(peek) = &self.peek else {
            return;
        };
        let live = &self.live;
        if room > needed || !live.has_room_under(peek, cx) {
            return;
        }
        if let Some(diff) = live.shown_diff() {
            let lines_above = live.settings.lines_above_edit;
            let top_before = diff.read(cx).top_visible_line(line.side());
            diff.update(cx, |diff, cx| jump_to_line(diff, line, lines_above, cx));
            // Opening one thing after another still goes back to where it began.
            let is_same_line = self
                .made_room
                .as_ref()
                .is_some_and(|made| made.line == *line);
            if !is_same_line {
                self.made_room = Some(MadeRoom {
                    line: line.clone(),
                    top_before,
                });
            }
        }
    }

    fn show_peek(&self, peek: &Peek, live: &LiveChanges, cx: &Context<Self>) -> AnyElement {
        let is_under_line = live.has_room_under(peek, cx);
        let height = px(live.settings.opened_code_height as f32);
        let (title, body) = match &peek.content {
            PeekContent::Message(text) => (
                div().child(text.clone()).into_any_element(),
                div().into_any_element(),
            ),
            PeekContent::Commits(shown) => (
                div()
                    .id("commits")
                    .flex_1()
                    .min_w_0()
                    .max_h(px(live.settings.opened_commit_height as f32))
                    .overflow_y_scroll()
                    .child(show_commits(shown, cx))
                    .into_any_element(),
                div().into_any_element(),
            ),
            PeekContent::Choice(choice) => (
                div().child(choice.title.clone()).into_any_element(),
                show_choice(choice, peek.under.clone(), height, cx).into_any_element(),
            ),
            PeekContent::File(state) => {
                let path = state.read(cx).files()[0].path().clone();
                let is_changed = live.files.contains_key(path.as_str());
                let title = if is_changed {
                    self.show_way_to_change(state, path.clone(), cx)
                } else {
                    div().child(path.clone()).into_any_element()
                };
                let code = self
                    .show_code(state, LinkIn::Peek, cx)
                    .decorations(live.mark_new_lines(&path, cx))
                    .header_visible(false);
                (title, code.into_any_element())
            }
        };
        let close = Button::new("close-peek")
            .ghost()
            .small()
            .icon(IconName::Close)
            .accessibility_label(t!("review.close").to_string())
            .on_click(cx.listener(|review, _, _, cx| {
                review.close_opened(cx);
            }));
        let is_file = matches!(peek.content, PeekContent::File(_));
        let has_body = is_file || matches!(peek.content, PeekContent::Choice(..));

        div()
            .flex()
            .flex_col()
            .w_full()
            .when(!is_under_line, |panel| panel.h_full())
            .when(is_under_line, |card| {
                card.border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .overflow_hidden()
                    .when(is_file, |card| card.h(height))
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .bg(cx.theme().sidebar)
                    .child(title)
                    .child(close),
            )
            .children(has_body.then(|| {
                div()
                    .when(is_file, |space| space.flex_1().min_h_0())
                    .child(body)
            }))
            .into_any_element()
    }

    /// The path of opened code that changed too, as a link to that change.
    fn show_way_to_change(
        &self,
        state: &Entity<DiffState>,
        path: SharedString,
        cx: &Context<Self>,
    ) -> AnyElement {
        let state = state.clone();
        Button::new("go-to-change")
            .link()
            .small()
            .label(path.clone())
            .tooltip(t!("review.go_to_change").to_string())
            .on_click(cx.listener(move |review, _, _, cx| {
                let top = state.read(cx).top_visible_line(DiffSide::Modified);
                let place = Place {
                    path: path.to_string(),
                    line: top.map_or(1, |top| top.line()),
                };
                review.show_line(position_of(&place), cx);
            }))
            .into_any_element()
    }

    pub(super) fn is_showing_files(&self, window: &Window) -> bool {
        self.shows_files
            .unwrap_or_else(|| self.live.has_room(window))
    }

    fn show_panels(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let live = &self.live;
        let changes = self.show_changes(live, cx);
        if !self.is_showing_files(window) {
            return changes;
        }
        let files = resizable_panel()
            .size(px(live.settings.side_panel_width as f32))
            .size_range(px(NARROWEST_PANEL)..Pixels::MAX)
            // Drawn again only when it changes, not on every scroll through the code.
            .child(
                AnyView::from(self.side_panel.clone())
                    .cached(StyleRefinement::default().size_full()),
            );
        h_resizable("files-and-code")
            .child(files)
            .child(resizable_panel().child(changes))
            .into_any_element()
    }

    /// Above the code of one group: what it is, and the way to the next.
    fn show_group_bar(&self, live: &LiveChanges, cx: &Context<Self>) -> Option<impl IntoElement> {
        let Page::Group(shown) = &live.page else {
            return None;
        };
        let group = live.listed_groups.get(shown.number)?;
        let quiet = cx.theme().muted_foreground;
        let panel = self.side_panel.read(cx);
        let position = panel.position_of(&live.listed, shown.number);
        let position = position.map(|(number, count)| {
            let text = t!("group.position", number = number, count = count);
            div().flex_none().text_color(quiet).child(text.to_string())
        });
        let repository = panel.name_of(&live.listed);
        let is_last = panel.is_last_group(&live.listed, shown.number);
        let overview = Button::new("overview")
            .ghost()
            .small()
            .label(t!("panel.overview").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.show_overview(cx)));
        let previous = Button::new("previous-group")
            .ghost()
            .small()
            .icon(IconName::ArrowUp)
            .tooltip(t!("group.previous").to_string())
            .accessibility_label(t!("group.previous").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.show_previous_group(cx)));
        let next = Button::new("next-group")
            .ghost()
            .small()
            .icon(IconName::ArrowDown)
            .tooltip(t!("group.next").to_string())
            .accessibility_label(t!("group.next").to_string())
            .disabled(is_last)
            .on_click(cx.listener(|review, _, _, cx| review.show_next_group(cx)));
        let finish = Button::new("finish-group")
            .primary()
            .small()
            .label(t!("group.finish").to_string())
            .tooltip(t!("group.finish_key").to_string())
            .on_click(cx.listener(|review, _, window, cx| review.finish_group(window, cx)));
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .px_3()
                .py_1()
                .text_sm()
                .border_b_1()
                .border_color(cx.theme().border)
                .children(position)
                .child(div().min_w_0().truncate().child(group.title.clone()))
                .children(repository.map(|name| div().flex_none().child(name)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(quiet)
                        .child(group.folder.clone()),
                )
                .child(overview)
                .child(div().flex().flex_none().child(previous).child(next))
                .child(finish),
        )
    }

    fn show_changes(&self, live: &LiveChanges, cx: &Context<Self>) -> AnyElement {
        let page = match live.shown_diff() {
            _ if self.is_trying() => div().into_any_element(),
            _ if matches!(live.page, Page::PullRequest) => {
                self.pull_request_page.clone().into_any_element()
            }
            _ if live.changes.files().is_empty() => show_message(
                t!("review.empty", base = live.source.base)
                    .to_string()
                    .into(),
            ),
            None if matches!(live.page, Page::WebPages) => self.pages.clone().into_any_element(),
            None => self.show_start(live, cx),
            Some(state) if state.read(cx).files().is_empty() => {
                show_message(t!("review.nothing_since_comments").to_string().into())
            }
            Some(state) => self.show_changed_code(live, state, cx),
        };
        let page = div()
            .flex()
            .flex_col()
            .size_full()
            .children(self.show_group_bar(live, cx))
            .children(show_group_note(live, cx))
            .children(show_missing(live, cx))
            .children(self.show_search(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(page)
                    .children(self.show_large(cx)),
            );
        let panels = v_resizable("review").child(resizable_panel().child(page));
        let below = self
            .peek
            .as_ref()
            .filter(|peek| !live.has_room_under(peek, cx));
        match below {
            Some(peek) => panels
                .child(resizable_panel().child(self.show_peek(peek, live, cx)))
                .into_any_element(),
            None => panels.into_any_element(),
        }
    }

    fn show_opened(&self, cx: &Context<Self>) -> AnyElement {
        match &self.peek {
            Some(peek) => self.show_peek(peek, &self.live, cx),
            None => div().into_any_element(),
        }
    }

    /// Where code moved, the latest edit, and the change the reader is at.
    fn mark_lines(&self, live: &LiveChanges, cx: &Context<Self>) -> Vec<DiffDecoration> {
        let current_change = self.current_change.iter().map(|current| &current.line);
        let current_lines = live.latest_edit.iter().chain(current_change).map(|line| {
            DiffDecoration::new(DiffLineRange::new(
                line.path().clone(),
                line.side(),
                line.line(),
                line.line(),
            ))
        });
        // The last one on a line is shown, so the change the reader is at wins.
        live.mark_moved(cx)
            .into_iter()
            .chain(current_lines)
            .collect()
    }

    /// Pictures, the code that was opened in place, and what the notes find.
    fn show_between(
        &self,
        live: &LiveChanges,
        state: &Entity<DiffState>,
        cx: &Context<Self>,
    ) -> Vec<BetweenCode> {
        let review = cx.entity();
        let opened = self
            .peek
            .as_ref()
            .filter(|peek| live.has_room_under(peek, cx))
            .and_then(|peek| peek.under.clone())
            .map(|line| BetweenCode {
                place: DiffAnnotation::line(OPENED_CODE, line),
                show: Box::new(move |cx| review.update(cx, |review, cx| review.show_opened(cx))),
            });
        let notes = ReviewNotes::show_between(&self.notes, |line| live.place_on_page(line), cx);
        self.show_previews_in(state, cx)
            .into_iter()
            .chain(opened)
            .chain(notes)
            .collect()
    }

    fn show_changed_code(
        &self,
        live: &LiveChanges,
        state: &Entity<DiffState>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let marked_lines = self.mark_lines(live, cx);
        let moved_counts = live.count_moved();
        let reviewed = live.reviewed_paths.clone();
        let since_review = live.files_since_review();
        let shown_whole = match live.page {
            Page::Group(_) => live.shown_whole.clone(),
            Page::PullRequest
            | Page::Overview
            | Page::WebPages
            | Page::AllChanges
            | Page::SinceComments(_) => HashSet::new(),
        };
        let quiet = cx.theme().muted_foreground;
        let review = cx.entity();
        let commented = review.clone();
        let said_in = count_said_in_files(self.comments.read(cx));
        let is_live = self.is_live();
        let is_own = self.comments.read(cx).pull_request().is_none();
        let diff = self
            .show_code(state, LinkIn::Changes, cx)
            .decorations(marked_lines)
            .render_header_suffix(move |file, _, cx| {
                let path = file.path().clone();
                let is_since_review = since_review.contains(&path);
                let choice = (is_since_review || shown_whole.contains(path.as_str()))
                    .then(|| show_since_review_choice(path.clone(), is_since_review, &review));
                let moved = moved_counts.get(&path).map(|count| {
                    let text = t!("moved.count", count = count).to_string();
                    div().text_color(quiet).child(text)
                });
                let can_edit = is_live && is_own && file.status() != DiffFileStatus::Deleted;
                let buttons = show_file_buttons(&path, can_edit, &review);
                let said = said_in.get(path.as_str());
                let said = said.map(|&count| show_way_to_said(&path, count, &review, quiet));
                let review = review.clone();
                let mark = Mark::of(reviewed.contains(path.as_str()));
                let mark = show_reviewed_mark_with_text(format!("review {path}"), mark, cx)
                    .on_click(move |_, _, cx| {
                        review.update(cx, |review, cx| review.toggle_seen(&path, cx));
                    });
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(moved)
                    .children(is_since_review.then(|| {
                        div()
                            .text_color(quiet)
                            .child(t!("review.since_review").to_string())
                    }))
                    .children(choice)
                    .children(said)
                    .child(buttons)
                    .child(mark)
            });
        let diff = show_marks(diff, mark_ways_to_moved(live, &cx.entity()));
        div()
            .size_full()
            // Any way of moving through the code means the reader takes over.
            .capture_any_mouse_down(cx.listener(|review, click: &MouseDownEvent, window, cx| {
                review.room_below_click = window.viewport_size().height - click.position.y;
                review.pause_following(cx);
            }))
            .capture_key_down(cx.listener(|review, _, _, cx| review.pause_following(cx)))
            .child(Comments::show_in(
                &self.comments,
                diff,
                state,
                move |position, cx| commented.read(cx).as_new_line(position),
                self.show_between(live, state, cx),
                |line| live.place_on_page(line),
                cx,
            ))
            .into_any_element()
    }
}

/// What an AI tool wrote about the group on screen.
fn show_group_note(live: &LiveChanges, cx: &Context<LoadedReview>) -> Option<impl IntoElement> {
    let Page::Group(shown) = &live.page else {
        return None;
    };
    let note = live.listed_groups.get(shown.number)?.note.as_ref()?;
    let id = format!("note of {}", shown.number);
    Some(
        div()
            .flex_none()
            .w_full()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(show_linked_text(id.into(), note, cx)),
    )
}

fn show_file_buttons(path: &SharedString, can_edit: bool, review: &Entity<LoadedReview>) -> Div {
    let edit = can_edit.then(|| show_edit_button(path.clone(), review));
    div()
        .flex()
        .gap_2()
        .child(show_comment_button(path.clone(), review))
        .children(edit)
}

fn show_comment_button(path: SharedString, review: &Entity<LoadedReview>) -> Button {
    let review = review.clone();
    Button::new(SharedString::from(format!("comment on {path}")))
        .ghost()
        .xsmall()
        .label(t!("review.comment").to_string())
        .tooltip(t!("review.comment_reason").to_string())
        .on_click(move |_, window, cx| {
            review.update(cx, |review, cx| {
                review.comment_on_file(path.clone(), window, cx);
            });
        })
}

fn show_edit_button(path: SharedString, review: &Entity<LoadedReview>) -> Button {
    let review = review.clone();
    Button::new(SharedString::from(format!("edit {path}")))
        .ghost()
        .xsmall()
        .label(t!("review.edit").to_string())
        .tooltip(t!("review.edit_reason").to_string())
        .on_click(move |_, _, cx| {
            review.update(cx, |review, cx| review.open_in_editor(Some(&path), cx));
        })
}

fn show_since_review_choice(
    path: SharedString,
    is_since_review: bool,
    review: &Entity<LoadedReview>,
) -> Button {
    let review = review.clone();
    let text = if is_since_review {
        t!("review.show_whole_change")
    } else {
        t!("review.show_since_review")
    };
    Button::new(SharedString::from(format!("since review {path}")))
        .link()
        .small()
        .label(text.to_string())
        .on_click(move |_, _, cx| {
            review.update(cx, |review, cx| {
                review.show_whole_change(&path, is_since_review, cx);
            });
        })
}

pub(super) fn show_message(text: SharedString) -> AnyElement {
    div()
        .flex()
        .size_full()
        .items_center()
        .justify_center()
        .child(Label::new(text))
        .into_any_element()
}

fn show_choice(
    choice: &PlaceChoice,
    under: Option<DiffLinePosition>,
    height: Pixels,
    cx: &Context<LoadedReview>,
) -> impl IntoElement {
    let quiet = cx.theme().muted_foreground;
    let way = choice.way;
    let buttons = choice.places.iter().enumerate().map(|(number, found)| {
        let (chosen, under) = (found.place.clone(), under.clone());
        let name = found.place.path.rsplit('/').next().unwrap_or_default();
        let place = format!("{name}:{}", found.place.line);
        Button::new(number)
            .ghost()
            .small()
            .w_full()
            .overflow_hidden()
            .accessibility_label(place.clone())
            .tooltip(found.place.path.clone())
            .child(
                div()
                    .flex()
                    .w_full()
                    .gap_3()
                    .child(div().flex_none().child(place))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(quiet)
                            .child(found.code.clone()),
                    ),
            )
            .on_click(cx.listener(move |review, _, _, cx| {
                review.open_place(&chosen, way, under.clone(), cx)
            }))
    });
    div()
        .id("places")
        .flex()
        .flex_col()
        .w_full()
        .max_h(height)
        .p_2()
        .overflow_y_scroll()
        .children(buttons)
}
