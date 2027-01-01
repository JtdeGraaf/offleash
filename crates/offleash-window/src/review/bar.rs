//! The bar above a review. Where you are is on the left, and how to look at it on the right.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, assets, div,
};
use rust_i18n::t;

use crate::jump::Step;
use crate::menus::menu_item;
use crate::notice::show_closable_notice;
use crate::review::groups::Page;
use crate::review::loaded::LoadedReview;
use crate::review::view::{NextChange, NextGroup, PreviousChange, PreviousGroup, show_message};
use crate::review::{Content, Review};

impl Render for Review {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The code or the draft takes it when there is one. Without focus here, the keys would do nothing.
        let wants_focus = std::mem::take(&mut self.wants_focus) && self.loaded().is_none();
        if wants_focus || window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        self.make_pickers(window, cx);
        let page = div().flex().flex_col().size_full().track_focus(&self.focus);
        let close = cx.listener(|review, _, _, cx| {
            review.notice = None;
            cx.notify();
        });
        let notice = self.notice.as_ref();
        let notice = notice.map(|text| show_closable_notice("close-bar-notice", text, cx, close));
        let body = match &self.content {
            Content::Loading => show_message(t!("review.loading").to_string().into()),
            Content::Failed(reason) => show_message(reason.clone()),
            Content::Changes(loaded) => loaded.clone().into_any_element(),
        };
        page.child(self.show_bar(window, cx))
            .children(notice)
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl Review {
    fn show_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let loaded = self.loaded().cloned();
        let has_room = loaded
            .as_ref()
            .is_none_or(|loaded| loaded.read(cx).live.has_room(window));
        let ways = loaded.as_ref().map(|loaded| {
            loaded.update(cx, |loaded, cx| {
                loaded.show_ways(window, cx).into_any_element()
            })
        });
        // That page has all of it.
        let is_on_page = |page: &Page| matches!(page, Page::PullRequest);
        let away = loaded.clone();
        let away = away.filter(|loaded| !is_on_page(&loaded.read(cx).live.page));
        let tools = loaded.map(|loaded| loaded.update(cx, |loaded, cx| loaded.show_tools(cx)));
        let shown = self.pull_request.read(cx);
        let state = shown.show_state(cx);
        let newer = shown.has_newer_commits().then(|| {
            let text = t!("pull_request.newer_commits_short").to_string();
            Button::new("newer-commits")
                .ghost()
                .small()
                .flex_none()
                .tooltip(t!("pull_request.newer_commits").to_string())
                .accessibility_label(text.clone())
                .child(div().text_color(cx.theme().warning).child(text))
        });
        let ways_to_it = away.map(|loaded| {
            // Both lead to the same page, and newer commits matter more.
            newer.or(state).map(move |way| {
                let loaded = loaded.clone();
                way.on_click(move |_, _, cx| {
                    loaded.update(cx, |loaded, cx| loaded.show_pull_request(cx));
                })
            })
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .text_sm()
            .bg(cx.theme().sidebar)
            .children(ways)
            .child(self.show_comparison(has_room, cx).into_any_element())
            .children(ways_to_it.into_iter().flatten())
            .children(tools.into_iter().flatten())
            .children(self.about.version.branch().map(|_| {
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
}

impl LoadedReview {
    /// The files, and the way back and forward.
    fn show_ways(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let is_showing_files = self.is_showing_files(window);
        let files = show_icon("toggle-files", IconName::PanelLeft, t!("panel.toggle")).on_click(
            cx.listener(move |review, _, _, cx| {
                review.shows_files = Some(!is_showing_files);
                cx.notify();
            }),
        );
        let go_back = show_icon("go-back", IconName::ChevronLeft, t!("review.go_back"))
            .disabled(!self.history.has_back() && self.review_before().is_none())
            .on_click(cx.listener(|review, _, _, cx| review.go_back(cx)));
        let go_forward = show_icon(
            "go-forward",
            IconName::ChevronRight,
            t!("review.go_forward"),
        )
        .disabled(!self.history.has_forward())
        .on_click(cx.listener(|review, _, _, cx| review.go_forward(cx)));
        div()
            .flex()
            .flex_none()
            .child(files)
            .child(go_back)
            .child(go_forward)
    }

    fn show_tools(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        // The overview has the next step itself.
        let is_elsewhere = !matches!(self.live.page, Page::Overview);
        let send = self
            .show_send(cx)
            .filter(|_| is_elsewhere || !self.is_all_reviewed(cx));
        let send = send.map(|send| send.outline().into_any_element());
        let since_comments = self.show_since_comments_choice(cx);
        let since_comments = since_comments.filter(|_| is_elsewhere);
        let since_comments = since_comments.map(IntoElement::into_any_element);
        let is_own = self.comments.read(cx).pull_request().is_none();
        let can_follow = self.is_live() && is_own && !matches!(self.live.page, Page::WebPages);
        // Whoever follows has to see that, and how to stop.
        let follow = (can_follow && self.is_following).then(|| Self::show_follow(cx));
        let view = self.show_view_menu(can_follow, cx);
        send.into_iter()
            .chain(since_comments)
            .chain(self.show_undo(cx).map(IntoElement::into_any_element))
            .chain(follow.map(IntoElement::into_any_element))
            .chain(view)
            .collect()
    }

    /// Null when nothing was marked as reviewed.
    fn show_undo(&self, cx: &Context<Self>) -> Option<Button> {
        let count = self.side_panel.read(cx).count_marked_last();
        if count == 0 {
            return None;
        }
        let undo = Button::new("undo-reviewed")
            .ghost()
            .small()
            .label(t!("review.undo_reviewed").to_string())
            .tooltip(t!("review.undo_reviewed_hint").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.undo_finish(cx)));
        Some(undo)
    }

    /// The next step, for whoever is done reading. Null when no comment is waiting.
    pub(super) fn show_send(&self, cx: &Context<Self>) -> Option<Button> {
        let comments = self.comments.read(cx);
        let button = Button::new("send-comments").small();
        if comments.pull_request().is_some() {
            let held = comments.counts().held;
            let button = button
                .label(send_text(held))
                .tooltip(t!("review.send_to_check").to_string())
                .on_click(cx.listener(|review, _, _, cx| review.finish_pull_request(cx)));
            return (held > 0).then_some(button);
        }
        let held = self.side_panel.read(cx).count_held(cx);
        let count: usize = held.iter().map(|(_, count)| count).sum();
        let label = send_text(count);
        let places = held.iter().map(|(name, count)| format!("{name}: {count}"));
        let places = places.collect::<Vec<_>>().join(", ");
        let button = button
            .label(label)
            .when(held.len() > 1, |button| button.tooltip(places))
            .on_click(cx.listener(|review, _, _, cx| {
                review
                    .side_panel
                    .update(cx, |panel, cx| panel.send_held(cx));
            }));
        (count > 0).then_some(button)
    }

    /// One that was opened from the list has no agent yet, so the user gets the words to ask one.
    fn finish_pull_request(&mut self, cx: &mut Context<Self>) {
        let comments = self.comments.read(cx);
        let is_someone_elses = comments.pull_request().is_some();
        let request = comments.request_for_agent();
        let has_agent = comments.session().is_some();
        self.comments
            .update(cx, |comments, cx| comments.send_held(cx));
        if is_someone_elses && !has_agent {
            cx.write_to_clipboard(ClipboardItem::new_string(request));
            self.notify_about(t!("review.request_copied").to_string(), cx);
        }
    }

    fn show_follow(cx: &Context<Self>) -> Button {
        Button::new("follow")
            .ghost()
            .small()
            .icon(assets::IconName::Radio)
            .label(t!("review.follow").to_string())
            .selected(true)
            .tooltip(t!("review.follow_hint").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.set_following(false, cx)))
    }

    /// How to look at the code, and where to go in it. Null when none of that works on this page.
    fn show_view_menu(&self, can_follow: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let has_code = self.live.shown_diff().is_some();
        if !has_code && !can_follow {
            return None;
        }
        let review = cx.entity();
        // Null when the page is not a group.
        let is_last_group = match &self.live.page {
            Page::Group(shown) => {
                let panel = self.side_panel.read(cx);
                Some(panel.is_last_group(&self.live.listed, shown.number))
            }
            _ => None,
        };
        let (is_split, hides_spaces, is_following) = (
            self.live.settings.side_by_side,
            self.live.settings.hide_spaces,
            self.is_following,
        );
        let menu = Button::new("view")
            .ghost()
            .small()
            .flex_none()
            .label(t!("review.view").to_string())
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let menu = menu.when(has_code, |menu| {
                    let split =
                        menu_item(t!("review.side_by_side"), &review, move |review, _, cx| {
                            review.set_side_by_side(!is_split, cx);
                        });
                    let spaces =
                        menu_item(t!("review.hide_spaces"), &review, move |review, _, cx| {
                            review.set_hide_spaces(!hides_spaces, cx);
                        });
                    menu.item(split.checked(is_split))
                        .item(spaces.checked(hides_spaces))
                });
                let menu = menu.when(can_follow, |menu| {
                    let follow = menu_item(t!("review.follow"), &review, move |review, _, cx| {
                        review.set_following(!is_following, cx);
                    });
                    menu.item(follow.checked(is_following))
                });
                let menu = menu.when(has_code, |menu| {
                    let next =
                        menu_item(t!("review.next_change"), &review, |review, window, cx| {
                            review.step(Step::Next, window, cx);
                        });
                    let previous = menu_item(
                        t!("review.previous_change"),
                        &review,
                        |review, window, cx| {
                            review.step(Step::Previous, window, cx);
                        },
                    );
                    menu.separator()
                        .item(next.action(Box::new(NextChange)))
                        .item(previous.action(Box::new(PreviousChange)))
                });
                menu.when_some(is_last_group, |menu, is_last| {
                    let next = menu_item(t!("group.next"), &review, |review, _, cx| {
                        review.show_next_group(cx);
                    });
                    let previous = menu_item(t!("group.previous"), &review, |review, _, cx| {
                        review.show_previous_group(cx);
                    });
                    menu.item(next.action(Box::new(NextGroup)).disabled(is_last))
                        .item(previous.action(Box::new(PreviousGroup)))
                })
            });
        Some(menu.into_any_element())
    }
}

fn show_icon(id: &'static str, icon: impl Into<Icon>, text: impl ToString) -> Button {
    let text = text.to_string();
    Button::new(id)
        .ghost()
        .small()
        .icon(icon)
        .tooltip(text.clone())
        .accessibility_label(text)
}

fn send_text(count: usize) -> String {
    let text = match count {
        1 => t!("review.send_comment"),
        count => t!("review.send_comments", count = count),
    };
    text.to_string()
}
