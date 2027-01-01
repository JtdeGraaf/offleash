//! The strip with the inbox and every open review.

use std::ops::Range;

use gpui_kit::component::button::{
    Button, ButtonCustomVariant, ButtonRounded, ButtonVariants as _,
};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, IconName, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Div, Entity, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
    transparent_black,
};
use offleash_core::comments::CommentCounts;
use rust_i18n::t;

use crate::review::Review;
use crate::session::{show_status, status_hint};
use crate::setup::Setup;
use crate::shell::tabs::OpenReview;
use crate::shell::{SettingsTab, Shell, ShowSettings};

const WIDEST_TAB: f32 = 300.;

impl Shell {
    pub(super) fn show_tabs(&self, cx: &Context<Self>) -> impl IntoElement {
        let shell = cx.weak_entity();
        let shell_for_menu = shell.clone();
        // Not a tab, because it has to stay in sight when the tabs scroll.
        let inbox = self.show_inbox_tab(cx);
        let titles = self.tab_titles(cx);
        let strip = self.tabs.in_strip();
        // For each tab, the review to do something with.
        let fronts: Vec<usize> = strip.iter().map(|tab| self.tabs.front_of(tab)).collect();
        let together: Vec<bool> = strip.iter().map(|tab| tab.len() > 1).collect();
        let shown = self.tabs.shown();
        // The settings come after the reviews.
        let settings_place = strip.len();
        let selected = if self.shows_settings() {
            Some(settings_place)
        } else {
            shown.and_then(|shown| strip.iter().position(|tab| tab.contains(&shown)))
        };
        let tabs = strip.iter().zip(titles);
        let tabs: Vec<Tab> = tabs
            .map(|(tab, title)| self.show_tab(tab, title, cx))
            .collect();
        let fronts_for_menu = fronts.clone();
        let tabs = TabBar::new("tabs")
            .max_width(px(WIDEST_TAB))
            .when_some(self.show_tools(cx), TabBar::suffix)
            .track_scroll(&self.tab_scroll)
            .prefix(inbox)
            .children(tabs)
            .children(self.show_settings_tab(cx))
            .on_click(move |&clicked, window, cx| {
                let (shell, front) = (shell.clone(), fronts.get(clicked).copied());
                // After the click gave the focus to the tab, or the code would not keep it.
                window.defer(cx, move |window, cx| {
                    // The shell is gone when the window closed in the meantime.
                    let _ = shell.update(cx, |shell, cx| match front {
                        Some(front) => shell.show_review(front, cx),
                        None => shell.show_settings(window, cx),
                    });
                });
            })
            .context_menu(move |tab, menu, _, cx| {
                if tab == settings_place {
                    let shell = shell_for_menu.clone();
                    let close = PopupMenuItem::new(t!("window.close").to_string());
                    return menu.item(close.on_click(move |_, _, cx| {
                        let _ = shell.update(cx, |shell, cx| shell.close_settings(cx));
                    }));
                }
                let (index, is_together) = (fronts_for_menu[tab], together[tab]);
                let has_session = shell_for_menu
                    .read_with(cx, |shell, cx| shell.session_in(index, cx).is_some())
                    .unwrap_or_default();
                // Tabs can move while the menu is open.
                let review = shell_for_menu
                    .read_with(cx, |shell, _| shell.tabs.reviews()[index].review.clone())
                    .ok();
                let item = |text: String, action: fn(&mut Shell, usize, &mut Context<Shell>)| {
                    let (shell, review) = (shell_for_menu.clone(), review.clone());
                    PopupMenuItem::new(text).on_click(move |_, _, cx| {
                        let _ = shell.update(cx, |shell, cx| {
                            let index = shell
                                .tabs
                                .find(|open| Some(&open.review) == review.as_ref());
                            if let Some(index) = index {
                                action(shell, index, cx);
                            }
                        });
                    })
                };
                menu.when(has_session, |menu| {
                    menu.item(item(t!("session.open").to_string(), Shell::open_session))
                })
                .when(is_together, |menu| {
                    menu.item(item(t!("window.take_apart").to_string(), Shell::take_apart))
                })
                .item(item(t!("window.close").to_string(), Shell::close_review))
            });
        match selected {
            Some(shown) => tabs.selected_index(shown),
            None => tabs,
        }
    }
}

impl Shell {
    /// What the reviews in a tab are together, or what its session calls itself, or the title of someone else's pull
    /// request, or else the branch.
    pub(super) fn tab_titles(&self, cx: &App) -> Vec<SharedString> {
        let tabs = self.tabs.in_strip().into_iter();
        tell_apart(tabs.map(|tab| {
            let reviews = &self.tabs.reviews()[tab];
            let review = reviews[0].review.read(cx);
            if let Some(together) = &reviews[0].together {
                return (
                    together.title.clone(),
                    names_of_repositories(reviews, cx).into(),
                );
            }
            let session = review.session().and_then(|session| session.name.as_ref());
            match session {
                Some(name) => (name.into(), review.name().clone()),
                None => {
                    let title = review.pull_request().read(cx).title();
                    let title = title.filter(|_| review.is_someone_elses(cx));
                    let title = title.unwrap_or_else(|| review.name().clone());
                    (title, review.repository().clone())
                }
            }
        }))
    }

    /// It looks like the other tabs.
    fn show_inbox_tab(&self, cx: &Context<Self>) -> Div {
        let is_shown = self.tabs.shown().is_none() && !self.shows_settings();
        let theme = cx.theme();
        let (behind, color) = if is_shown {
            (theme.tab_active, theme.tab_active_foreground)
        } else {
            (transparent_black(), theme.tab_foreground)
        };
        let look = ButtonCustomVariant::new(cx)
            .foreground(color)
            .hover_foreground(theme.tab_active_foreground)
            .active(theme.tab_active);
        let inbox = Button::new("inbox")
            .custom(look)
            .small()
            .h_full()
            .px_3()
            .rounded(ButtonRounded::None)
            .label(t!("inbox.title").to_string())
            .selected(is_shown)
            .on_click(cx.listener(|shell, _, _, cx| shell.show_inbox(cx)));
        let tab = div().flex().h_8().bg(behind).child(inbox);
        tab.border_r_1().border_color(theme.border)
    }

    /// Null when it is only tried out.
    fn show_tools(&self, cx: &Context<Self>) -> Option<Div> {
        let setup = self.setup.as_ref()?;
        let gear = Button::new("settings")
            .ghost()
            .small()
            .icon(IconName::Settings)
            .tooltip_with_action(t!("settings.title").to_string(), &ShowSettings, None)
            .on_click(cx.listener(|shell, _, window, cx| shell.show_settings(window, cx)));
        let tools = div().flex().items_center().gap_1().h_8().px_1();
        let tools = tools.children(setup.read(cx).show_outdated(setup));
        Some(tools.child(Setup::show_bell(setup)).child(gear))
    }

    /// Null when they are closed.
    fn show_settings_tab(&self, cx: &Context<Self>) -> Option<Tab> {
        if self.settings_tab == SettingsTab::Closed {
            return None;
        }
        let title = t!("settings.title").to_string();
        let close = Button::new("close-settings")
            .ghost()
            .xsmall()
            .icon(IconName::Close)
            .accessibility_label(t!("window.close_tab", title = title).to_string())
            .on_click(cx.listener(|shell, _, _, cx| {
                cx.stop_propagation();
                shell.close_settings(cx);
            }));
        let tab = Tab::new()
            .label(title)
            .suffix(div().flex().items_center().pr_1().child(close))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|shell, _, _, cx| shell.close_settings(cx)),
            );
        Some(tab)
    }

    fn show_tab(&self, tab: &Range<usize>, title: SharedString, cx: &Context<Self>) -> Tab {
        let reviews = &self.tabs.reviews()[tab.clone()];
        let front = self.tabs.front_of(tab);
        // The one of the review on screen, or else of any other.
        let with_session = [front].into_iter().chain(tab.clone());
        let with_session = with_session
            .into_iter()
            .find(|&index| self.session_in(index, cx).is_some());
        let review = self.tabs.reviews()[with_session.unwrap_or(front)]
            .review
            .read(cx);
        let status = review.session().and_then(|session| session.status);
        let news = show_news(reviews, cx);
        let comments_go_to = match review.session() {
            Some(_) => status_hint(status, review.is_someone_elses(cx)),
            None => t!("session.none_hint").to_string().into(),
        };
        let status_button = status.zip(with_session).map(|(status, index)| {
            let open = cx.listener(move |shell, _, _, cx| shell.open_session(index, cx));
            show_status(("session", index), status, &comments_go_to, cx, open)
        });
        let close = Button::new(("close-tab", front))
            .ghost()
            .xsmall()
            .icon(IconName::Close)
            .accessibility_label(t!("window.close_tab", title = title).to_string())
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.close_review(front, cx);
            }));
        let hint = if reviews.len() > 1 {
            format!("{}. {comments_go_to}", names_of_repositories(reviews, cx))
        } else {
            let (repository, name) = (review.repository(), review.name());
            format!("{repository}: {name}. {comments_go_to}")
        };
        Tab::new()
            .label(title)
            .suffix(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pr_1()
                    .children(news)
                    .children(status_button)
                    .child(close),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |shell, _, _, cx| shell.close_review(front, cx)),
            )
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
    }
}

fn names_of_repositories(reviews: &[OpenReview<Entity<Review>>], cx: &App) -> String {
    let mut names: Vec<&str> = Vec::new();
    for open in reviews {
        let name = open.review.read(cx).repository().as_ref();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

/// What the user can do something about comes first. Null without news.
fn show_news(reviews: &[OpenReview<Entity<Review>>], cx: &App) -> Option<Div> {
    let counts = reviews.iter().map(|open| open.review.read(cx));
    let counts = counts.map(|review| review.count_comments(cx));
    let counts = counts.fold(CommentCounts::default(), CommentCounts::and);
    let (text, color) = if reviews.iter().any(|open| open.is_unseen) {
        (t!("window.new"), cx.theme().link)
    } else if counts.needs_user > 0 {
        let text = t!("window.needs_user", count = counts.needs_user);
        (text, cx.theme().warning)
    } else if counts.answered > 0 {
        let text = t!("window.answered", count = counts.answered);
        (text, cx.theme().foreground)
    } else {
        return None;
    };
    Some(div().text_color(color).child(text.to_string()))
}

/// Adds the second text to the titles that would be the same.
pub(super) fn tell_apart(
    titles: impl Iterator<Item = (SharedString, SharedString)>,
) -> Vec<SharedString> {
    let titles: Vec<_> = titles.collect();
    let is_only_one = |title| titles.iter().filter(|(other, _)| other == title).count() == 1;
    let full_titles = titles.iter().map(|(title, more)| {
        if is_only_one(title) {
            return title.clone();
        }
        let full = t!("window.title_and_more", title = title, more = more);
        full.to_string().into()
    });
    full_titles.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_titles_that_are_the_same_say_more() {
        let titles = [
            ("Fix login", "step-2"),
            ("main", "shop"),
            ("Fix login", "step-1"),
        ];

        let shown = tell_apart(
            titles
                .into_iter()
                .map(|(title, more)| (title.into(), more.into())),
        );

        assert_eq!(shown, ["Fix login (step-2)", "main", "Fix login (step-1)"]);
    }
}
