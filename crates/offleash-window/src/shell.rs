use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div,
};

use crate::inbox::{Inbox, WorktreeOpened};
use crate::review::{Opened, Review, ReviewClosed};

/// The whole window: the inbox, or the worktree opened from it.
pub struct Shell {
    inbox: Entity<Inbox>,
    review: Option<Entity<Review>>,
}

impl Shell {
    pub fn new(opened: Option<Opened>, cx: &mut Context<Self>) -> Self {
        let inbox = cx.new(|_| Inbox::new());
        cx.subscribe(&inbox, |shell, _, event: &WorktreeOpened, cx| {
            shell.open(Opened::from(&event.0), cx);
        })
        .detach();

        let mut shell = Self {
            inbox,
            review: None,
        };
        match opened {
            Some(opened) => shell.open(opened, cx),
            None => shell.show_inbox(cx),
        }
        shell
    }

    fn open(&mut self, opened: Opened, cx: &mut Context<Self>) {
        self.inbox.update(cx, |inbox, _| inbox.pause());
        let review = cx.new(|cx| Review::open(opened, cx));
        cx.subscribe(&review, |shell, _, _: &ReviewClosed, cx| {
            shell.show_inbox(cx)
        })
        .detach();
        self.review = Some(review);
        cx.notify();
    }

    fn show_inbox(&mut self, cx: &mut Context<Self>) {
        self.review = None;
        self.inbox.update(cx, |inbox, cx| inbox.keep_reading(cx));
        cx.notify();
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);
        match &self.review {
            Some(review) => page.child(review.clone()),
            None => page.child(self.inbox.clone()),
        }
    }
}
