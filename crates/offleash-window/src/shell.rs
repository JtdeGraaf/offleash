use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::label::Label;
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div,
};

use offleash_core::mcp::start_server;
use offleash_core::settings::{SettingsFile, find_data_folder};
use rust_i18n::t;

use crate::inbox::{Inbox, WorktreeOpened};
use crate::review::{Opened, Review, ReviewClosed};

/// The whole window: the inbox, or the worktree opened from it.
pub struct Shell {
    inbox: Entity<Inbox>,
    review: Option<Entity<Review>>,
    notice: Option<SharedString>,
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
            notice: offer_tools(),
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
        let notice = self.notice.iter().map(|notice| {
            let text = Label::new(notice.clone()).text_color(cx.theme().warning);
            div().flex_none().px_3().py_1().child(text)
        });
        let page = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .children(notice);
        let view = div().flex_1().min_h_0();
        page.child(match &self.review {
            Some(review) => view.child(review.clone()),
            None => view.child(self.inbox.clone()),
        })
    }
}

/// Lets AI tools connect, or tells why they can't.
fn offer_tools() -> Option<SharedString> {
    let start = || -> Result<(), String> {
        let folder = find_data_folder().map_err(|error| error.to_string())?;
        let settings = SettingsFile::in_folder(&folder)
            .read()
            .map_err(|error| error.to_string())?;
        start_server(settings.mcp_port, &folder).map_err(|error| error.to_string())?;
        Ok(())
    };
    let reason = start().err()?;
    Some(
        t!("agent.not_connected", reason = reason)
            .to_string()
            .into(),
    )
}
