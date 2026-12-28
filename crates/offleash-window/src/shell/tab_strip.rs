//! The strip with the inbox and every open review.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, IconName, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Entity, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use rust_i18n::t;

use crate::review::Review;
use crate::session::{show_status, status_hint};
use crate::setup::Setup;
use crate::setup::keys::show_keys;
use crate::shell::Shell;
use crate::shell::tabs::OpenReview;

const WIDEST_TAB: f32 = 300.;

impl Shell {
    pub(super) fn show_tabs(&self, cx: &Context<Self>) -> impl IntoElement {
        let shell = cx.weak_entity();
        let shell_for_menu = shell.clone();
        // Not a tab, because it has to stay in sight when the tabs scroll.
        let inbox = Button::new("inbox")
            .ghost()
            .small()
            .label(t!("inbox.title").to_string())
            .selected(self.tabs.shown().is_none())
            .on_click(cx.listener(|shell, _, _, cx| shell.show_inbox(cx)));
        let titles = self.tab_titles(cx);
        let reviews = self.tabs.reviews().iter().zip(titles).enumerate();
        let tabs = TabBar::new("tabs")
            .max_width(px(WIDEST_TAB))
            .track_scroll(&self.tab_scroll)
            .prefix(div().flex().items_center().h_8().px_1().child(inbox))
            .children(reviews.map(|(index, (open, title))| show_tab(index, title, open, cx)))
            .on_click(move |&clicked, _, cx| {
                let shell = shell.clone();
                // After the click gave the focus to the tab, or the code would not keep it.
                cx.defer(move |cx| {
                    // The shell is gone when the window closed in the meantime.
                    let _ = shell.update(cx, |shell, cx| shell.show_review(clicked, cx));
                });
            })
            .context_menu(move |index, menu, _, cx| {
                let has_session = shell_for_menu
                    .read_with(cx, |shell, cx| shell.session_in(index, cx).is_some())
                    .unwrap_or_default();
                let item = |text: String, action: fn(&mut Shell, usize, &mut Context<Shell>)| {
                    let shell = shell_for_menu.clone();
                    PopupMenuItem::new(text).on_click(move |_, _, cx| {
                        let _ = shell.update(cx, |shell, cx| action(shell, index, cx));
                    })
                };
                menu.when(has_session, |menu| {
                    menu.item(item(t!("session.open").to_string(), Shell::open_session))
                })
                .item(item(t!("window.close").to_string(), Shell::close_review))
            });
        let tabs = tabs.when_some(self.setup.as_ref(), |tabs, setup| {
            let about_offleash = div().flex().items_center().gap_1().h_8().px_1();
            tabs.suffix(
                about_offleash
                    .children(setup.read(cx).show_outdated(setup))
                    .child(Setup::show_bell(setup))
                    .child(show_keys())
                    .child(Setup::show_settings(setup, cx)),
            )
        });
        match self.tabs.shown() {
            Some(shown) => tabs.selected_index(shown),
            None => tabs,
        }
    }
}

impl Shell {
    /// What each session calls itself, or else the branch.
    fn tab_titles(&self, cx: &App) -> Vec<SharedString> {
        let reviews = self.tabs.reviews().iter().map(|open| open.review.read(cx));
        tell_apart(reviews.map(|review| {
            let session = review.session().and_then(|session| session.name.as_ref());
            match session {
                Some(name) => (name.into(), review.name().clone()),
                None => (review.name().clone(), review.repository().clone()),
            }
        }))
    }
}

/// Adds the second text to the titles that would be the same.
fn tell_apart(titles: impl Iterator<Item = (SharedString, SharedString)>) -> Vec<SharedString> {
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

fn show_tab(
    index: usize,
    title: SharedString,
    open: &OpenReview<Entity<Review>>,
    cx: &Context<Shell>,
) -> Tab {
    let review = open.review.read(cx);
    let session = review.session();
    let status = session.and_then(|session| session.status);
    let counts = review.count_comments(cx);
    // What the user can do something about comes first.
    let news = if open.is_unseen {
        Some((t!("window.new").to_string(), cx.theme().link))
    } else if counts.needs_user > 0 {
        let text = t!("window.needs_user", count = counts.needs_user).to_string();
        Some((text, cx.theme().warning))
    } else if counts.answered > 0 {
        let text = t!("window.answered", count = counts.answered).to_string();
        Some((text, cx.theme().success))
    } else {
        None
    };
    let comments_go_to = match session {
        Some(_) => status_hint(status, review.is_someone_elses(cx)),
        None => t!("session.none_hint").to_string().into(),
    };
    let status_button = status.map(|status| {
        let open = cx.listener(move |shell, _, _, cx| shell.open_session(index, cx));
        show_status(("session", index), status, &comments_go_to, cx, open)
    });
    let news = news.map(|(text, color)| div().text_color(color).child(text));
    let close = Button::new(("close-tab", index))
        .ghost()
        .xsmall()
        .icon(IconName::Close)
        .accessibility_label(t!("window.close_tab", title = title).to_string())
        .on_click(cx.listener(move |shell, _, _, cx| {
            cx.stop_propagation();
            shell.close_review(index, cx);
        }));
    let hint = format!(
        "{}: {}. {comments_go_to}",
        review.repository(),
        review.name()
    );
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
            cx.listener(move |shell, _, _, cx| shell.close_review(index, cx)),
        )
        .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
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
