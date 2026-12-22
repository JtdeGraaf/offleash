use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div};
use rust_i18n::t;

pub struct Inbox;

impl Render for Inbox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(Label::new(t!("inbox.empty").to_string()))
    }
}
