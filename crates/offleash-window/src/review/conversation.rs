//! The page of the pull request: what it is, and what was said there. The user's own comments are never on it.

use std::collections::HashMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollAnchor, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use offleash_core::comments::About;
use rust_i18n::t;

use crate::comments::{Comments, ShownDiscussion, show_message};
use crate::menus::{menu_item, show_more};
use crate::pull_requests::{PullRequestDescription, PullRequestInReview, show_way_to_website};
use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;
use crate::review::overview::show_start_button;
use crate::sections::{WIDEST_REMS, show_section};
use crate::side_panel::{ListedPullRequest, ListedReview, SidePanel};

pub(super) struct PullRequestPage {
    listed: Entity<ListedReview>,
    side_panel: Entity<SidePanel>,
    comments: Entity<Comments>,
    pull_request: Entity<PullRequestInReview>,
    /// Also what is resolved, and long messages.
    shows_all: bool,
    scroll: ScrollHandle,
    /// The file to go to, with whether that still has to happen.
    wanted: Option<(String, bool)>,
    /// At what was said about that file.
    anchor: Option<ScrollAnchor>,
    /// The review only starts here once.
    has_started: bool,
}

pub(super) enum PullRequestPageEvent {
    /// Of the discussion with this link.
    CodeChosen(String),
    ReviewWanted,
}

impl EventEmitter<PullRequestPageEvent> for PullRequestPage {}

/// How many the page has, until the reader wants all of them.
const FIRST_DISCUSSIONS: usize = 4;
/// Of a long message, until then.
const FIRST_LINES: usize = 6;
/// The first one and the newest.
const FIRST_MESSAGES: usize = 2;

impl Render for PullRequestPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scroll_to_said(window, cx);
        let shown = self.pull_request.read(cx);
        let has_top = shown.has_something_to_show();
        let top = div().flex_1().min_w_0();
        let top = top.children(has_top.then(|| self.pull_request.clone()));
        let reading = shown.is_being_read().then(|| {
            let text = t!("pull_request.reading").to_string();
            div().text_color(cx.theme().muted_foreground).child(text)
        });
        let has_description = shown.has_description();
        let description =
            has_description.then(|| PullRequestDescription(self.pull_request.clone()));
        let has_more = self.side_panel.read(cx).has_files_to_review();
        let start = has_more.then(|| {
            let is_first = !self.listed.read(cx).has_reviewed_files();
            let start = show_start_button(is_first).primary();
            let start = start.on_click(cx.listener(|_, _, _, cx| {
                cx.emit(PullRequestPageEvent::ReviewWanted);
            }));
            div().flex().child(start)
        });
        let top = div()
            .flex()
            .items_start()
            .child(top.children(reading))
            .children(self.show_rest(cx));
        let about = div().flex().flex_col().gap_3().child(top);
        let about = about.children(self.show_warning(cx)).children(start);
        div()
            .id("pull-request-page")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .text_sm()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .w_full()
                    .max_w(rems(WIDEST_REMS))
                    .p_4()
                    .child(about)
                    .children(description)
                    .children(self.show_conversation(cx)),
            )
    }
}

impl PullRequestPage {
    pub(super) fn new(
        live: &LiveChanges,
        side_panel: &Entity<SidePanel>,
        comments: &Entity<Comments>,
        pull_request: Entity<PullRequestInReview>,
        cx: &mut App,
    ) -> Entity<Self> {
        let page = Self {
            listed: live.listed.clone(),
            side_panel: side_panel.clone(),
            comments: comments.clone(),
            pull_request,
            shows_all: false,
            scroll: ScrollHandle::new(),
            wanted: None,
            anchor: None,
            has_started: false,
        };
        cx.new(|cx| {
            cx.observe(&page.listed, |page: &mut Self, _, cx| page.list(cx))
                .detach();
            cx.observe(&page.comments, |page, _, cx| page.list(cx))
                .detach();
            cx.observe(&page.pull_request, |page, _, cx| page.list(cx))
                .detach();
            page.list(cx);
            page
        })
    }

    /// Null for the user's own work, or until the host answers.
    pub(super) fn title(&self, cx: &App) -> Option<SharedString> {
        self.comments.read(cx).pull_request()?;
        self.pull_request.read(cx).title()
    }

    /// Someone else's work starts with what it is for. Only once, and never away from what the reader does.
    pub(super) fn take_start(&mut self, cx: &App) -> bool {
        let comments = self.comments.read(cx);
        if self.has_started || comments.pull_request().is_none() {
            return false;
        }
        self.has_started = true;
        !self.listed.read(cx).has_reviewed_files() && comments.draft_about().is_none()
    }

    /// At the first thing that was said about this file.
    pub(super) fn go_to_said(&mut self, path: &str, cx: &mut Context<Self>) {
        self.anchor = Some(ScrollAnchor::for_handle(self.scroll.clone()));
        self.wanted = Some((path.to_owned(), true));
        // It could be one of those that are left out.
        self.shows_all = true;
        cx.notify();
    }

    /// For the list beside the code. What is new was seen when this page is on screen.
    fn list(&self, cx: &mut Context<Self>) {
        cx.notify();
        let is_on_page = self.listed.read(cx).is_at_pull_request();
        let new = self.pull_request.read(cx).new_messages();
        if is_on_page && new > 0 {
            self.pull_request
                .update(cx, |shown, cx| shown.see_messages(cx));
        }
        if !is_on_page {
            self.close_question(cx);
        }
        let comments = self.comments.read(cx);
        let discussions = comments.discussions();
        let has_one = self.pull_request.read(cx).has_something_to_show()
            || comments.pull_request().is_some()
            || !discussions.is_empty();
        let open = discussions.iter().filter(|one| !one.discussion.is_resolved);
        let listed = has_one.then_some(ListedPullRequest {
            open: open.count(),
            new: if is_on_page { 0 } else { new },
        });
        self.listed
            .update(cx, |list, cx| list.show_pull_request(listed, cx));
    }

    /// Only after drawing the page it is known where everything is.
    fn scroll_to_said(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, is_waiting)) = &mut self.wanted else {
            return;
        };
        if std::mem::take(is_waiting)
            && let Some(anchor) = self.anchor.clone()
        {
            anchor.scroll_to(window, cx);
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    /// The website, and for someone else's work that it is the user's own after all.
    fn show_rest(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let someone_elses = self.comments.read(cx).pull_request();
        let read = self.pull_request.read(cx);
        let link = read.link().map(str::to_owned);
        let link = link.or_else(|| someone_elses.map(ToString::to_string));
        let website = link.map(|link| show_way_to_website(link).into_any_element());
        let more = someone_elses.map(|_| {
            let page = cx.entity();
            let more = show_more("more for pull request");
            let more = more.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                menu.item(menu_item(t!("pull_request.own"), &page, |page, _, cx| {
                    let comments = page.comments.clone();
                    comments.update(cx, |comments, cx| {
                        comments.ask_to_end_pull_request_review(cx);
                    });
                }))
            });
            more.into_any_element()
        });
        website.into_iter().chain(more).collect()
    }

    /// False when there was no question.
    pub(super) fn close_question(&self, cx: &mut Context<Self>) -> bool {
        let asks = self.comments.read(cx).asks_to_end_pull_request();
        if asks {
            self.comments
                .update(cx, |comments, cx| comments.keep_pull_request_review(cx));
        }
        asks
    }

    fn end_pull_request(&self, cx: &mut Context<Self>) {
        self.comments
            .update(cx, |comments, cx| comments.end_pull_request_review(cx));
    }

    /// Null until the user says that it is their own work.
    fn show_warning(&self, cx: &Context<Self>) -> Option<Div> {
        let comments = self.comments.read(cx);
        if comments.pull_request().is_none() || !comments.asks_to_end_pull_request() {
            return None;
        }
        let text = t!("pull_request.really_own").to_string();
        let end = Button::new("end-pull-request")
            .outline()
            .small()
            .label(t!("pull_request.confirm_own").to_string())
            .on_click(cx.listener(|page, _, _, cx| page.end_pull_request(cx)));
        let keep = Button::new("keep-pull-request")
            .ghost()
            .small()
            .label(t!("comment.cancel").to_string())
            .on_click(cx.listener(|page, _, _, cx| {
                page.close_question(cx);
            }));
        let buttons = div().flex().gap_2().child(end).child(keep);
        let warning = div().flex().flex_col().gap_2().p_3();
        Some(
            warning
                .rounded(cx.theme().radius_lg)
                .bg(cx.theme().muted)
                .child(text)
                .child(buttons),
        )
    }

    /// Null when nobody said anything.
    fn show_conversation(&self, cx: &Context<Self>) -> Option<Div> {
        let discussions = self.comments.read(cx).discussions();
        let (resolved, open): (Vec<_>, Vec<_>) = discussions
            .iter()
            .enumerate()
            .partition(|(_, one)| one.discussion.is_resolved);
        let title = match (open.len(), resolved.len()) {
            (0, 0) => return None,
            (open, 0) => t!("conversation.open", count = open),
            (open, resolved) => {
                t!(
                    "conversation.with_resolved",
                    count = open,
                    resolved = resolved
                )
            }
        };
        let shows_all = self.shows_all;
        let has_more =
            !resolved.is_empty() || open.len() > FIRST_DISCUSSIONS || open.iter().any(is_long);
        let count = if shows_all {
            discussions.len()
        } else {
            FIRST_DISCUSSIONS
        };
        let resolved = resolved.into_iter().filter(|_| shows_all);
        let cards = open.into_iter().chain(resolved).take(count);
        let mut wanted = self.wanted.as_ref().map(|(path, _)| path.as_str());
        let cards = cards.map(|(number, shown)| {
            let is_wanted = wanted.is_some() && shown.path() == wanted;
            let anchor = is_wanted.then(|| self.anchor.clone()).flatten();
            wanted = wanted.filter(|_| !is_wanted);
            let id = ("said", number);
            let card = self.show_card(number, shown, cx);
            card.id(id).anchor_scroll(anchor)
        });
        let cards: Vec<_> = cards.collect();
        let toggle = has_more.then(|| {
            let label = if shows_all {
                t!("pull_request.show_less")
            } else {
                t!("conversation.show_all")
            };
            let toggle = Button::new("whole-conversation")
                .ghost()
                .small()
                .ml(rems(-0.5))
                .label(label.to_string())
                .on_click(cx.listener(|page, _, _, cx| {
                    page.shows_all = !page.shows_all;
                    cx.notify();
                }));
            div().flex().child(toggle)
        });
        let cards = div().flex().flex_col().gap_2().pt_1().children(cards);
        let section = show_section(title.to_string(), cx);
        Some(section.child(cards).children(toggle))
    }

    fn show_card(&self, number: usize, shown: &ShownDiscussion, cx: &Context<Self>) -> Div {
        let discussion = &shown.discussion;
        let quiet = cx.theme().muted_foreground;
        let messages = &discussion.messages;
        let left_out = if self.shows_all {
            0
        } else {
            messages.len().saturating_sub(FIRST_MESSAGES)
        };
        let lines = (!self.shows_all).then_some(FIRST_LINES);
        let show = |message| show_message(message, lines, cx);
        let gap = (left_out > 0).then(|| {
            let text = t!("conversation.left_out", count = left_out).to_string();
            div().text_color(quiet).child(text)
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().border)
            .when(discussion.is_resolved, |card| card.text_color(quiet))
            .child(show_place(number, shown, cx))
            .children(show_code(shown, cx))
            .child(show(&messages[0]))
            .children(gap)
            .children(messages.iter().skip(1 + left_out).map(show))
    }
}

/// Of each file, how much was said that is not resolved.
pub(super) fn count_said_in_files(comments: &Comments) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for one in comments.discussions() {
        if let Some(path) = one.path().filter(|_| !one.discussion.is_resolved) {
            *counts.entry(path.to_owned()).or_default() += 1;
        }
    }
    counts
}

/// The lines it is about, with a few around them. Null when it is not about a line.
fn show_code(shown: &ShownDiscussion, cx: &Context<PullRequestPage>) -> Option<Div> {
    let quiet = cx.theme().muted_foreground;
    let line = |number: Option<usize>, text: String, is_meant: bool| {
        let number = number.map(|number| number.to_string()).unwrap_or_default();
        let color = if is_meant {
            cx.theme().foreground
        } else {
            quiet
        };
        div()
            .flex()
            .w_full()
            .gap_3()
            .child(
                div()
                    .flex_none()
                    .w_8()
                    .text_right()
                    .text_color(quiet)
                    .child(number),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(color)
                    .child(text),
            )
    };
    let lines: Vec<Div> = match (shown.code(), &shown.discussion.about) {
        // Only what the host remembers of it.
        ([], About::Lines(place)) if !place.code.trim().is_empty() => {
            vec![line(None, place.code.clone(), true)]
        }
        (code, _) => {
            let code = code.iter();
            code.map(|one| line(Some(one.number), one.text.to_string(), one.is_meant))
                .collect()
        }
    };
    (!lines.is_empty()).then(|| {
        div()
            .w_full()
            .px_2()
            .py_1()
            .rounded(cx.theme().radius)
            .bg(cx.theme().muted)
            .font_family(cx.theme().mono_font_family.clone())
            .children(lines)
    })
}

/// In the header of a file. What was said itself is on its own page.
pub(super) fn show_way_to_said(
    path: &str,
    count: usize,
    review: &Entity<LoadedReview>,
    color: Hsla,
) -> Button {
    let label = t!("conversation.in_file", count = count).to_string();
    let (path, review) = (path.to_owned(), review.clone());
    Button::new(SharedString::from(format!("said in {path}")))
        .ghost()
        .small()
        .accessibility_label(label.clone())
        .child(Icon::from(IconName::MessageSquareText).text_color(color))
        .child(div().text_xs().text_color(color).child(count.to_string()))
        .tooltip(t!("conversation.in_file_hint").to_string())
        .on_click(move |_, _, cx| {
            review.update(cx, |review, cx| review.show_said_in(&path, cx));
        })
}

/// What it is about, which leads to the code, and the way to the website.
fn show_place(number: usize, shown: &ShownDiscussion, cx: &Context<PullRequestPage>) -> Div {
    let quiet = cx.theme().muted_foreground;
    let link = shown.discussion.link().to_owned();
    let place = match shown.place_text() {
        None => {
            let text = t!("conversation.on_everything").to_string();
            div().text_color(quiet).child(text)
        }
        Some(text) => {
            let link = link.clone();
            let place = Button::new(("conversation place", number))
                .link()
                .small()
                .label(text)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(PullRequestPageEvent::CodeChosen(link.clone()));
                }));
            div().flex().child(place)
        }
    };
    let state = shown.state_text();
    let state = (!state.is_empty()).then(|| div().text_color(quiet).child(state));
    let label = t!("pull_request.open_in_browser").to_string();
    let open = Button::new(("conversation link", number))
        .ghost()
        .xsmall()
        .icon(Icon::from(IconName::ExternalLink).text_color(quiet))
        .tooltip(label.clone())
        .accessibility_label(label)
        .on_click(move |_, _, cx| cx.open_url(&link));
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(place.flex_1().min_w_0().overflow_hidden())
        .children(state)
        .child(open)
}

fn is_long((_, shown): &(usize, &ShownDiscussion)) -> bool {
    let messages = &shown.discussion.messages;
    let has_many_lines = messages
        .iter()
        .any(|message| message.text.lines().count() > FIRST_LINES);
    messages.len() > FIRST_MESSAGES || has_many_lines
}
