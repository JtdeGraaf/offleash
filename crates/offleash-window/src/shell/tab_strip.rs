//! The strip with the inbox and every open review.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use rust_i18n::t;

use crate::session::{status_color, status_hint, status_text};
use crate::shell::{OpenReview, Shell};

const WIDEST_TAB: f32 = 300.;

impl Shell {
    pub(super) fn show_tabs(&self, cx: &Context<Self>) -> impl IntoElement {
        let shell = cx.weak_entity();
        let inbox = Tab::new().label(t!("inbox.title").to_string());
        let reviews = self.reviews.iter().enumerate();
        TabBar::new("tabs")
            .max_width(px(WIDEST_TAB))
            .track_scroll(&self.tab_scroll)
            .selected_index(self.shown.map_or(0, |shown| shown + 1))
            .child(inbox)
            .children(reviews.map(|(index, open)| show_tab(index, open, cx)))
            .on_click(move |&clicked, _, cx| {
                // The shell is gone when the window closed in the meantime.
                let _ = shell.update(cx, |shell, cx| match clicked.checked_sub(1) {
                    Some(review) => shell.show_review(review, cx),
                    None => shell.show_inbox(cx),
                });
            })
    }
}

fn show_tab(index: usize, open: &OpenReview, cx: &Context<Shell>) -> Tab {
    let review = open.review.read(cx);
    let session = review.session();
    let title: SharedString = session
        .and_then(|session| session.name.as_ref())
        .map_or(review.name().clone(), SharedString::from);
    let status = session.and_then(|session| session.status);
    let mark = if open.is_unseen {
        Some((t!("window.new").to_string().into(), cx.theme().link))
    } else {
        status.map(|status| (status_text(status), status_color(status, cx)))
    };
    let mark = mark.map(|(text, color)| div().text_color(color).child(text));
    let close = Button::new(("close-tab", index))
        .ghost()
        .xsmall()
        .icon(IconName::Close)
        .accessibility_label(t!("window.close_tab", title = title).to_string())
        .on_click(cx.listener(move |shell, _, _, cx| {
            cx.stop_propagation();
            shell.close_review(index, cx);
        }));
    let comments_go_to = match session {
        Some(_) => status_hint(status),
        None => t!("session.none_hint").to_string().into(),
    };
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
                .children(mark)
                .child(close),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |shell, _, _, cx| shell.close_review(index, cx)),
        )
        .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
}
