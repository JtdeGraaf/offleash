use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::diff::{
    Diff, DiffDecoration, DiffHunkSeparator, DiffLineRange, DiffSpanHighlight, DiffState,
};
use gpui_kit::component::label::Label;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, Context, CursorStyle, Entity, InteractiveElement as _, IntoElement,
    KeyBinding, MouseButton, NavigationDirection, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Window, actions, div, px,
    transparent_black,
};
use offleash_core::index::Place;
use rust_i18n::t;

use crate::comments::Comments;
use crate::peek::Peek;
use crate::review::live::LiveChanges;
use crate::review::{Content, Review};

actions!(review, [GoBack, GoForward, NextPart, PreviousPart]);

const KEY_CONTEXT: &str = "Review";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("alt-left", GoBack, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-right", GoForward, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-down", NextPart, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-up", PreviousPart, Some(KEY_CONTEXT)),
    ]);
}

impl Render for Review {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Without focus somewhere, the keys for back and forward would do nothing.
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let problem = self.comments.read(cx).problem();
        let unsaved = self
            .has_tried_to_leave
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
            .on_action(cx.listener(|review, _: &GoBack, _, cx| review.go_back(cx)))
            .on_action(cx.listener(|review, _: &GoForward, _, cx| review.go_forward(cx)))
            .on_action(cx.listener(|review, _: &NextPart, _, cx| review.show_next_part(cx)))
            .on_action(cx.listener(|review, _: &PreviousPart, _, cx| review.show_previous_part(cx)))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|review, _, _, cx| review.go_back(cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|review, _, _, cx| review.go_forward(cx)),
            )
            .child(self.show_bar(cx))
            .children(notices)
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl Review {
    fn show_code(&self, state: &Entity<DiffState>, cx: &Context<Self>) -> Diff {
        let review = cx.entity();
        let clicked_review = review.clone();
        let link = self.link.iter().map(|(line, columns)| {
            DiffSpanHighlight::new(line.clone(), columns.clone())
                .with_underline()
                .with_foreground(cx.theme().link)
                .with_background(transparent_black())
        });
        Diff::new(state)
            .size_full()
            // Git's own `@@` lines say nothing now the code around a change can be unfolded.
            .hunk_separator(DiffHunkSeparator::Simple)
            .span_highlights(link)
            .when(self.link.is_some(), |diff| {
                diff.text_cursor(CursorStyle::PointingHand)
            })
            .on_text_hover(move |position, modifiers, _, cx| {
                let position = position.filter(|_| modifiers.secondary(cx));
                review.update(cx, |review, cx| review.point_at(position, cx));
            })
            .on_text_click(move |position, click, _, cx| {
                if !click.modifiers().secondary(cx) {
                    return false;
                }
                clicked_review.update(cx, |review, cx| review.follow_link(position, cx));
                true
            })
    }

    fn show_peek(&self, peek: &Peek, cx: &Context<Self>) -> AnyElement {
        let (title, body) = match peek {
            Peek::Message(text) => (text.clone(), div().into_any_element()),
            Peek::Choice(places) => (
                t!("review.places", count = places.len()).to_string().into(),
                show_choice(places, cx).into_any_element(),
            ),
            Peek::File(state) => {
                let path = state.read(cx).files()[0].path().clone();
                let code = self.show_code(state, cx).header_visible(false);
                (path, code.into_any_element())
            }
        };
        let close = Button::new("close-peek")
            .ghost()
            .small()
            .icon(IconName::Close)
            .accessibility_label(t!("review.close").to_string())
            .on_click(cx.listener(|review, _, _, cx| {
                review.peek = None;
                cx.notify();
            }));

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .bg(cx.theme().sidebar)
                    .child(Label::new(title))
                    .child(close),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn show_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let back = Button::new("back")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .label(t!("review.back").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.leave(cx)));
        let follow = Switch::new("follow")
            .small()
            .label(t!("review.follow").to_string())
            .checked(self.is_following)
            .on_click(cx.listener(|review, is_on, _, cx| review.set_following(*is_on, cx)));
        let side_by_side = match &self.content {
            Content::Message(_) => None,
            Content::Changes(live) => Some(
                Switch::new("side-by-side")
                    .small()
                    .label(t!("review.side_by_side").to_string())
                    .checked(live.settings.side_by_side)
                    .on_click(cx.listener(|review, is_on, _, cx| {
                        review.set_side_by_side(*is_on, cx);
                    })),
            ),
        };
        let since = t!("review.since", base = self.base).to_string();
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
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_2()
            .py_1()
            .bg(cx.theme().sidebar)
            .child(back)
            .child(files)
            .child(div().flex().child(go_back).child(go_forward))
            .child(div().truncate().child(self.title.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(since),
            )
            .children(side_by_side)
            .child(follow)
    }

    fn is_showing_files(&self, window: &Window) -> bool {
        let Content::Changes(live) = &self.content else {
            return false;
        };
        let wide_enough = px(live.settings.side_panel_from_width as f32);
        self.shows_files
            .unwrap_or_else(|| window.viewport_size().width >= wide_enough)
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

    /// Above the code of one part: what it is, and the way to the next.
    fn show_part_bar(&self, live: &LiveChanges, cx: &Context<Self>) -> Option<impl IntoElement> {
        let number = live.shown_part.as_ref()?.number;
        let part = &live.parts[number];
        let quiet = cx.theme().muted_foreground;
        let title = part
            .step
            .as_ref()
            .map_or_else(|| part.name(), |step| step.name.as_str());
        let callers = part.step.as_ref().map(|step| match step.callers_outside {
            0 => t!("flow.callers", count = step.callers),
            outside => t!(
                "flow.callers_outside",
                count = step.callers,
                outside = outside
            ),
        });
        let lacks_test = part.step.as_ref().is_some_and(|step| !step.has_test);
        let no_test = lacks_test.then(|| {
            div()
                .flex_none()
                .text_color(quiet)
                .child(t!("flow.no_test").to_string())
        });
        let all = Button::new("all-changes")
            .ghost()
            .small()
            .label(t!("flow.all_changes").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.show_all_changes(cx)));
        let previous = Button::new("previous-part")
            .ghost()
            .small()
            .icon(IconName::ArrowUp)
            .tooltip(t!("flow.previous").to_string())
            .accessibility_label(t!("flow.previous").to_string())
            .disabled(number == 0)
            .on_click(cx.listener(|review, _, _, cx| review.show_previous_part(cx)));
        let next = Button::new("next-part")
            .ghost()
            .small()
            .icon(IconName::ArrowDown)
            .tooltip(t!("flow.next").to_string())
            .accessibility_label(t!("flow.next").to_string())
            .disabled(number + 1 == live.parts.len())
            .on_click(cx.listener(|review, _, _, cx| review.show_next_part(cx)));
        let finish = Button::new("finish-part")
            .primary()
            .small()
            .label(t!("flow.finish").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.finish_part(cx)));
        let position = t!(
            "flow.position",
            number = number + 1,
            count = live.parts.len()
        );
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
                .child(
                    div()
                        .flex_none()
                        .text_color(quiet)
                        .child(position.to_string()),
                )
                .child(div().min_w_0().truncate().child(title.to_owned()))
                .children(callers.map(|callers| {
                    div()
                        .flex_none()
                        .text_color(quiet)
                        .child(callers.to_string())
                }))
                .children(no_test)
                .child(div().flex_1())
                .child(all)
                .child(div().flex().flex_none().child(previous).child(next))
                .child(finish),
        )
    }

    fn show_changes(&self, live: &LiveChanges, cx: &Context<Self>) -> AnyElement {
        let latest_edit = live.latest_edit.iter().map(|line| {
            DiffDecoration::new(DiffLineRange::new(
                line.path().clone(),
                line.side(),
                line.line(),
                line.line(),
            ))
        });
        let reviewed = live.reviewed_paths.clone();
        let review = cx.entity();
        let commented = review.clone();
        let diff = self
            .show_code(live.shown_diff(), cx)
            .decorations(latest_edit);
        // A part has only some of a file, so there the mark is about the part.
        let diff = if live.shown_part.is_some() {
            diff
        } else {
            diff.render_header_suffix(move |file, _, _| {
                let path = file.path().clone();
                let review = review.clone();
                Checkbox::new(SharedString::from(format!("review {path}")))
                    .small()
                    .label(t!("review.reviewed").to_string())
                    .checked(reviewed.contains(path.as_str()))
                    .on_change(move |_, _, cx| {
                        review.update(cx, |review, cx| review.toggle_reviewed(&path, cx));
                    })
            })
        };
        let code = div()
            .size_full()
            // Any way of moving through the code means the reader takes over.
            .capture_any_mouse_down(cx.listener(|review, _, _, cx| review.pause_following(cx)))
            .capture_key_down(cx.listener(|review, _, _, cx| review.pause_following(cx)))
            .child(Comments::show_in(
                &self.comments,
                diff,
                live.shown_diff(),
                move |position, cx| commented.read(cx).as_new_line(position),
                cx,
            ));
        let code = if live.changes.files().is_empty() {
            show_message(t!("review.empty", base = self.base).to_string().into())
        } else {
            code.into_any_element()
        };
        let code = div()
            .flex()
            .flex_col()
            .size_full()
            .children(self.show_part_bar(live, cx))
            .child(div().flex_1().min_h_0().child(code));
        let panels = v_resizable("review").child(resizable_panel().child(code));
        match &self.peek {
            Some(peek) => panels
                .child(resizable_panel().child(self.show_peek(peek, cx)))
                .into_any_element(),
            None => panels.into_any_element(),
        }
    }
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

fn show_choice(places: &[Place], cx: &Context<Review>) -> impl IntoElement {
    let buttons = places.iter().enumerate().map(|(number, place)| {
        let chosen = place.clone();
        Button::new(number)
            .ghost()
            .small()
            .label(format!("{}:{}", place.path, place.line))
            .on_click(cx.listener(move |review, _, _, cx| review.go_to(&chosen, cx)))
    });
    div()
        .id("places")
        .flex()
        .flex_col()
        .items_start()
        .size_full()
        .p_2()
        .overflow_y_scroll()
        .children(buttons)
}
