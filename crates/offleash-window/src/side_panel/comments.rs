//! The user's comments in the list. What others said is on the page of the pull request.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnyElement, Context, Entity, IntoElement, ParentElement as _, Styled as _, div};
use offleash_core::comments::Comment;
use rust_i18n::t;

use crate::comments::{
    CommentChange, close_text, show_comment_status, show_conversation, text_for_page,
};
use crate::side_panel::listed::{ListedReview, PanelEvent};
use crate::side_panel::{SidePanel, tell};

/// How many things can be done with a comment, to give each button its own number.
const CHANGES: usize = 2;

/// `shown_branch` is null when a commit is checked out.
pub(super) fn show_comment(
    listed: &Entity<ListedReview>,
    comment: &Comment,
    shown_branch: Option<&str>,
    cx: &Context<SidePanel>,
) -> AnyElement {
    let branch = comment.branch.clone();
    let other_branch = branch.filter(|branch| shown_branch != Some(branch));
    let id = comment.id;
    let number = id as usize;
    let quiet = cx.theme().muted_foreground;
    let path = comment.about.path();
    let file = path.map(|path| path.rsplit_once('/').map_or(path, |(_, file)| file));
    let label = match (file, comment.about.lines()) {
        (None, _) => {
            let page = comment.about.page().map(text_for_page);
            page.unwrap_or_else(|| t!("comment.on_everything").to_string())
        }
        (Some(file), None) => file.to_owned(),
        (Some(file), Some(place)) => place.text_with(file),
    };
    let place = Button::new(("comment place", number))
        .link()
        .small()
        .label(label)
        .when_some(path.map(str::to_owned), |button, path| button.tooltip(path))
        .on_click(tell(listed, move || PanelEvent::CommentChosen(id)));
    let button = |change: CommentChange, text: String| {
        Button::new(("comment change", number * CHANGES + change as usize))
            .ghost()
            .small()
            .label(text)
            .on_click(tell(listed, move || PanelEvent::CommentChanged(id, change)))
    };
    let buttons = if comment.is_closed {
        vec![button(
            CommentChange::UndoClose,
            t!("comment.undo").to_string(),
        )]
    } else {
        vec![button(CommentChange::Close, close_text(comment))]
    };
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap_1()
        .p_2()
        .text_sm()
        .rounded(cx.theme().radius_lg)
        .bg(cx.theme().muted)
        .when(comment.is_closed, |card| card.text_color(quiet))
        .child(div().flex().child(place))
        .children(other_branch.map(|branch| {
            let text = t!("panel.in_branch", branch = branch).to_string();
            div().truncate().text_color(quiet).child(text)
        }))
        .children(show_conversation(comment, |_| None, cx))
        .child(
            div()
                .flex()
                .items_center()
                .child(show_comment_status(
                    comment,
                    listed.read(cx).session,
                    &listed.read(cx).request,
                    cx,
                ))
                .children(buttons),
        )
        .into_any_element()
}
