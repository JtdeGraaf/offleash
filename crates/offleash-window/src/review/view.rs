use std::collections::HashSet;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::diff::{
    Diff, DiffDecoration, DiffHunkSeparator, DiffLinePosition, DiffLineRange, DiffSide,
    DiffSpanHighlight, DiffState,
};
use gpui_kit::component::label::Label;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, Context, CursorStyle, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, KeyBinding, MouseButton, MouseDownEvent,
    NavigationDirection, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Window, actions, assets, div,
    px, transparent_black,
};
use offleash_core::index::Place;
use rust_i18n::t;

use crate::comments::{Comments, OpenedUnder};
use crate::peek::{FoundPlace, Peek, PeekContent, WayToOpen, position_of};
use crate::review::groups::Page;
use crate::review::live::{LiveChanges, jump_to_line};
use crate::review::moved::show_ways_to_moved;
use crate::review::navigation::MadeRoom;
use crate::review::past::{show_commits, show_missing};
use crate::review::stepping::Step;
use crate::review::{Content, Review};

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
        NextHit,
        PreviousHit,
        CloseOpened,
        FinishGroup,
        CommentOnChange,
        OpenInEditor
    ]
);

const KEY_CONTEXT: &str = "Review";
/// What Windows takes for a double click, unless the user chose another time.
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(500);

/// Which code a link is in.
#[derive(Clone, Copy)]
enum LinkIn {
    Changes,
    Peek,
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("alt-left", GoBack, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-right", GoForward, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-down", NextGroup, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-up", PreviousGroup, Some(KEY_CONTEXT)),
        KeyBinding::new("f7", NextChange, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-f7", PreviousChange, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-f", FindInCode, Some(KEY_CONTEXT)),
        KeyBinding::new("f3", NextHit, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-f3", PreviousHit, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", CloseOpened, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-enter", FinishGroup, Some(KEY_CONTEXT)),
        KeyBinding::new("f4", OpenInEditor, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-c", CommentOnChange, Some(KEY_CONTEXT)),
    ]);
}

impl Render for Review {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Without focus somewhere, the keys for back and forward would do nothing.
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        self.update_search(cx);
        self.make_pickers(window, cx);
        if std::mem::take(&mut self.wants_focus_on_code)
            && let Content::Changes(live) = &self.content
        {
            match live.shown_diff() {
                Some(diff) => diff.focus_handle(cx).focus(window, cx),
                None => self.focus.focus(window, cx),
            }
        }
        let loose_draft = self.has_loose_draft(cx).then(|| {
            self.comments
                .update(cx, |comments, cx| comments.show_loose_draft(cx))
        });
        let problem = self.comments.read(cx).problem();
        let unsaved = self
            .has_tried_to_leave(cx)
            .then(|| SharedString::from(t!("review.not_saved_yet").to_string()));
        let notices = self
            .notice
            .iter()
            .chain(problem)
            .chain(&unsaved)
            .map(|notice| {
                let text = Label::new(notice.clone()).text_color(cx.theme().warning);
                div().flex_none().px_3().py_1().child(text)
            });
        let body = match &self.content {
            Content::Message(text) => show_message(text.clone()),
            Content::Changes(live) => self.show_live(live, window, cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|review, _: &FindInCode, window, cx| {
                review.open_search(window, cx);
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
                // Escape is for the comment first.
                if review.comments.read(cx).draft_line().is_some() || review.peek.is_none() {
                    cx.propagate();
                } else {
                    review.close_opened(cx);
                }
            }))
            .on_action(cx.listener(|review, _: &GoBack, _, cx| review.go_back(cx)))
            .on_action(cx.listener(|review, _: &GoForward, _, cx| review.go_forward(cx)))
            .on_action(cx.listener(|review, _: &NextGroup, _, cx| review.show_next_group(cx)))
            .on_action(
                cx.listener(|review, _: &PreviousGroup, _, cx| review.show_previous_group(cx)),
            )
            .on_action(cx.listener(|review, _: &FinishGroup, _, cx| review.finish_group(cx)))
            .on_action(cx.listener(|review, _: &CommentOnChange, window, cx| {
                review.comment_on_change(window, cx);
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
            .child(self.show_bar(window, cx))
            .children(notices)
            .children(loose_draft.flatten())
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl Review {
    /// Whether text is being written for a line that is gone, or that is not on this page while the reader leaves.
    fn has_loose_draft(&self, cx: &App) -> bool {
        let Content::Changes(live) = &self.content else {
            return false;
        };
        let comments = self.comments.read(cx);
        let Some(line) = comments.draft_line() else {
            return false;
        };
        let is_on_page = live.shown_diff().is_some_and(|diff| {
            let diff = diff.read(cx);
            let mut files = diff.files().iter();
            files.any(|file| file.path() == line.path()) && !diff.is_file_collapsed(line.path())
        });
        let is_gone = !live.files.contains_key(line.path().as_str());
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
        if let Content::Changes(live) = &self.content {
            let needed = px(live.settings.opened_code_height as f32);
            self.make_room(line, room, needed, cx);
        }
    }

    /// Moves a line up when what opened under it would fall off the screen.
    pub(super) fn make_room(
        &mut self,
        line: &DiffLinePosition,
        room: Pixels,
        needed: Pixels,
        cx: &mut Context<Self>,
    ) {
        let (Some(peek), Content::Changes(live)) = (&self.peek, &self.content) else {
            return;
        };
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
            PeekContent::Choice(places, way) => (
                div()
                    .child(t!("review.places", count = places.len()).to_string())
                    .into_any_element(),
                show_choice(places, *way, peek.under.clone(), height, cx).into_any_element(),
            ),
            PeekContent::File(state) => {
                let path = state.read(cx).files()[0].path().clone();
                let is_changed = live.files.contains_key(path.as_str());
                let title = if is_changed {
                    self.show_way_to_change(state, path, cx)
                } else {
                    div().child(path).into_any_element()
                };
                let code = self
                    .show_code(state, LinkIn::Peek, cx)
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

    fn show_bar(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let follow = Button::new("follow")
            .ghost()
            .small()
            .icon(assets::IconName::Radio)
            .when(self.has_wide_window(window), |button| {
                button.label(t!("review.follow").to_string())
            })
            .accessibility_label(t!("review.follow").to_string())
            .selected(self.is_following)
            .tooltip(t!("review.follow_hint").to_string())
            .on_click(cx.listener(|review, _, _, cx| {
                review.set_following(!review.is_following, cx);
            }));
        let side_by_side = match &self.content {
            Content::Message(_) => None,
            Content::Changes(live) => {
                let is_on = live.settings.side_by_side;
                Some(
                    Button::new("side-by-side")
                        .ghost()
                        .small()
                        .icon(assets::IconName::Columns2)
                        .selected(is_on)
                        .tooltip(t!("review.side_by_side").to_string())
                        .accessibility_label(t!("review.side_by_side").to_string())
                        .on_click(cx.listener(move |review, _, _, cx| {
                            review.set_side_by_side(!is_on, cx);
                        })),
                )
            }
        };
        let go_back = Button::new("go-back")
            .ghost()
            .small()
            .icon(IconName::ChevronLeft)
            .tooltip(t!("review.go_back").to_string())
            .accessibility_label(t!("review.go_back").to_string())
            .disabled(!self.history.has_back())
            .on_click(cx.listener(|review, _, _, cx| review.go_back(cx)));
        let go_forward = Button::new("go-forward")
            .ghost()
            .small()
            .icon(IconName::ChevronRight)
            .tooltip(t!("review.go_forward").to_string())
            .accessibility_label(t!("review.go_forward").to_string())
            .disabled(!self.history.has_forward())
            .on_click(cx.listener(|review, _, _, cx| review.go_forward(cx)));
        let previous_change = Button::new("previous-change")
            .ghost()
            .small()
            .icon(IconName::ChevronUp)
            .tooltip(t!("review.previous_change").to_string())
            .accessibility_label(t!("review.previous_change").to_string())
            .on_click(cx.listener(|review, _, window, cx| {
                review.step(Step::Previous, window, cx);
            }));
        let next_change = Button::new("next-change")
            .ghost()
            .small()
            .icon(IconName::ChevronDown)
            .tooltip(t!("review.next_change").to_string())
            .accessibility_label(t!("review.next_change").to_string())
            .on_click(cx.listener(|review, _, window, cx| {
                review.step(Step::Next, window, cx);
            }));
        let held = self.comments.read(cx).count_held();
        let send = (held > 0).then(|| {
            Button::new("send-comments")
                .primary()
                .small()
                .label(t!("review.send_comments", count = held).to_string())
                .on_click(cx.listener(|review, _, _, cx| {
                    review
                        .comments
                        .update(cx, |comments, cx| comments.send_held(cx));
                }))
        });
        let files = Button::new("toggle-files")
            .ghost()
            .small()
            .icon(IconName::PanelLeft)
            .tooltip(t!("panel.toggle").to_string())
            .accessibility_label(t!("panel.toggle").to_string())
            .on_click(cx.listener(|review, _, window, cx| {
                review.shows_files = Some(!review.is_showing_files(window));
                cx.notify();
            }));
        // Where you are is on the left, and how to look at it on the right.
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .text_sm()
            .bg(cx.theme().sidebar)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .child(files)
                    .child(go_back)
                    .child(go_forward),
            )
            .child(self.show_comparison(window, cx))
            .children(self.show_pull_request(cx))
            .children(send)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .child(previous_change)
                    .child(next_change)
                    .children(side_by_side),
            )
            .children(self.is_live().then_some(follow))
            .children(self.version.branch().map(|_| {
                div()
                    .id("not-live")
                    .flex_none()
                    .text_color(cx.theme().muted_foreground)
                    .tooltip(|window, cx| {
                        Tooltip::new(t!("review.not_live_reason").to_string()).build(window, cx)
                    })
                    .child(t!("review.not_live").to_string())
            }))
    }

    fn is_showing_files(&self, window: &Window) -> bool {
        let Content::Changes(live) = &self.content else {
            return false;
        };
        self.shows_files.unwrap_or_else(|| live.has_room(window))
    }

    pub(super) fn has_wide_window(&self, window: &Window) -> bool {
        match &self.content {
            Content::Changes(live) => live.has_room(window),
            Content::Message(_) => true,
        }
    }

    fn show_live(&self, live: &LiveChanges, window: &Window, cx: &Context<Self>) -> AnyElement {
        let changes = self.show_changes(live, cx);
        if !self.is_showing_files(window) {
            return changes;
        }
        let files = resizable_panel()
            .size(px(live.settings.side_panel_width as f32))
            // Drawn again only when it changes, not on every scroll through the code.
            .child(
                AnyView::from(live.side_panel.clone())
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
        let count = live
            .listed_groups
            .iter()
            .filter(|group| group.number.is_some())
            .count();
        let position = group.number.map(|number| {
            let text = t!("group.position", number = number, count = count);
            div().flex_none().text_color(quiet).child(text.to_string())
        });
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
            .disabled(shown.number + 1 == live.groups.len())
            .on_click(cx.listener(|review, _, _, cx| review.show_next_group(cx)));
        let finish = Button::new("finish-group")
            .primary()
            .small()
            .label(t!("group.finish").to_string())
            .tooltip(t!("group.finish_key").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.finish_group(cx)));
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(cx.theme().border)
                .children(position)
                .child(div().min_w_0().truncate().child(group.title.clone()))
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
            _ if live.changes.files().is_empty() => {
                show_message(t!("review.empty", base = self.base).to_string().into())
            }
            None => self.show_start(live, cx),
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
            .child(div().flex_1().min_h_0().child(page));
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
        match (&self.peek, &self.content) {
            (Some(peek), Content::Changes(live)) => self.show_peek(peek, live, cx),
            _ => div().into_any_element(),
        }
    }

    fn show_changed_code(
        &self,
        live: &LiveChanges,
        state: &Entity<DiffState>,
        cx: &Context<Self>,
    ) -> AnyElement {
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
        let marked_lines = live.mark_moved(cx).into_iter().chain(current_lines);
        let moved_counts = live.count_moved();
        let reviewed = live.reviewed_paths.clone();
        let since_review = live.files_since_review();
        let shown_whole = match live.page {
            Page::Group(_) => live.shown_whole.clone(),
            Page::Overview | Page::AllChanges => HashSet::new(),
        };
        let marked = since_review.clone();
        let quiet = cx.theme().muted_foreground;
        let review = cx.entity();
        let commented = review.clone();
        let shown = review.clone();
        let opened = self
            .peek
            .as_ref()
            .filter(|peek| live.has_room_under(peek, cx))
            .and_then(|peek| peek.under.clone())
            .map(|line| OpenedUnder {
                line,
                show: Box::new(move |cx| shown.update(cx, |review, cx| review.show_opened(cx))),
            });
        let is_live = self.is_live();
        let diff = self
            .show_code(state, LinkIn::Changes, cx)
            .decorations(marked_lines)
            .render_header_suffix(move |file, _, _| {
                let path = file.path().clone();
                let is_since_review = marked.contains(&path);
                let choice = (is_since_review || shown_whole.contains(path.as_str()))
                    .then(|| show_since_review_choice(path.clone(), is_since_review, &review));
                let moved = moved_counts.get(&path).map(|count| {
                    let text = t!("moved.count", count = count).to_string();
                    div().text_color(quiet).child(text)
                });
                let (opened, reader) = (path.clone(), review.clone());
                let edit = is_live.then(|| {
                    Button::new(SharedString::from(format!("edit {path}")))
                        .ghost()
                        .xsmall()
                        .label(t!("review.edit").to_string())
                        .tooltip(t!("review.edit_reason").to_string())
                        .on_click(move |_, _, cx| {
                            reader.update(cx, |review, cx| {
                                review.open_in_editor(Some(&opened), cx);
                            });
                        })
                });
                let review = review.clone();
                let checkbox = Checkbox::new(SharedString::from(format!("review {path}")))
                    .small()
                    .label(t!("review.reviewed").to_string())
                    .checked(reviewed.contains(path.as_str()))
                    .on_change(move |_, _, cx| {
                        review.update(cx, |review, cx| review.toggle_reviewed(&path, cx));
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
                    .children(edit)
                    .child(checkbox)
            });
        let diff = show_ways_to_moved(diff, live, cx.entity());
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
                opened,
                &since_review,
                cx,
            ))
            .into_any_element()
    }
}

/// What an AI tool wrote about the group on screen.
fn show_group_note(live: &LiveChanges, cx: &App) -> Option<impl IntoElement> {
    let Page::Group(shown) = &live.page else {
        return None;
    };
    let note = live.listed_groups.get(shown.number)?.note.clone()?;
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
            .child(note),
    )
}

fn show_since_review_choice(
    path: SharedString,
    is_since_review: bool,
    review: &Entity<Review>,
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

fn show_message(text: SharedString) -> AnyElement {
    div()
        .flex()
        .size_full()
        .items_center()
        .justify_center()
        .child(Label::new(text))
        .into_any_element()
}

fn show_choice(
    places: &[FoundPlace],
    way: WayToOpen,
    under: Option<DiffLinePosition>,
    height: Pixels,
    cx: &Context<Review>,
) -> impl IntoElement {
    let quiet = cx.theme().muted_foreground;
    let buttons = places.iter().enumerate().map(|(number, found)| {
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
