use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AppContext as _, AsyncWindowContext, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, WeakEntity, Window, div,
};
use offleash_core::inbox::find_worktree;
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::window::{WindowLock, WindowRequest, WindowRequests};
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::inbox::{Inbox, WorktreeOpened};
use crate::review::{ComparisonChosen, Opened, Review, ReviewClosed};

/// The whole window: the inbox, or the worktree opened from it.
pub struct Shell {
    data_folder: PathBuf,
    inbox: Entity<Inbox>,
    review: Option<Entity<Review>>,
    notice: Option<SharedString>,
    /// Asked for while a comment was being written.
    waiting: Option<Opened>,
    /// About closing the window with a comment that is not saved.
    has_warned: bool,
    _listening: Option<Task<()>>,
    _lock: WindowLock,
}

impl Shell {
    pub fn new(
        lock: WindowLock,
        data_folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let inbox = cx.new(|_| Inbox::new());
        cx.subscribe(&inbox, |shell, _, event: &WorktreeOpened, cx| {
            shell.open(Opened::from(&event.0), cx);
        })
        .detach();

        let mut shell = Self {
            data_folder,
            inbox,
            review: None,
            notice: None,
            waiting: None,
            has_warned: false,
            _listening: None,
            _lock: lock,
        };
        shell.show_inbox(cx);
        let closing = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            closing
                .update(cx, |shell, cx| shell.can_close(cx))
                .unwrap_or(true)
        });
        match shell.listen(window, cx) {
            Ok(listening) => shell._listening = Some(listening),
            Err(reason) => {
                let text = t!("window.not_reachable", reason = reason).to_string();
                shell.notice = Some(text.into());
            }
        }
        shell
    }

    /// Does what other programs ask for, starting with what this window was opened for.
    fn listen(&self, window: &Window, cx: &mut Context<Self>) -> Result<Task<()>, String> {
        let settings = SettingsFile::in_folder(&self.data_folder)
            .read()
            .map_err(|error| error.text())?;
        let requests = WindowRequests::open(&self.data_folder).map_err(|error| error.text())?;
        let refresh_time = Duration::from_millis(settings.refresh_milliseconds);
        Ok(cx.spawn_in(window, async move |shell, cx| {
            let mut known_version = None;
            loop {
                // A database that is busy for a moment gets another try.
                let version = requests.version().ok();
                if version != known_version
                    && let Ok(request) = requests.take()
                {
                    known_version = version;
                    if let Some(request) = request
                        && !Self::answer(request, settings.clone(), &shell, cx).await
                    {
                        return;
                    }
                }
                cx.background_executor().timer(refresh_time).await;
            }
        }))
    }

    /// The first try with a comment that isn't saved only warns. The second one closes.
    fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(review) = self
            .review
            .as_ref()
            .filter(|review| review.read(cx).is_writing(cx))
        else {
            self.has_warned = false;
            return true;
        };
        if self.has_warned {
            return true;
        }
        self.has_warned = true;
        review.update(cx, |review, cx| review.ask_to_save(cx));
        false
    }

    /// False when the window is gone.
    async fn answer(
        request: WindowRequest,
        settings: Settings,
        shell: &WeakEntity<Self>,
        cx: &mut AsyncWindowContext,
    ) -> bool {
        let found = match request.worktree.clone() {
            Some(folder) => Some(
                cx.background_spawn(async move { find_worktree(&folder, &settings) })
                    .await,
            ),
            None => None,
        };
        let answered = shell.update_in(cx, |shell, window, cx| {
            window.activate_window();
            match found {
                Some(Ok(worktree)) => shell.open_asked(Opened::asked(&worktree, request), cx),
                Some(Err(error)) => {
                    let text = t!("window.not_shown", reason = error.text()).to_string();
                    shell.notice = Some(text.into());
                    cx.notify();
                }
                None => {}
            }
        });
        answered.is_ok()
    }

    fn open_asked(&mut self, opened: Opened, cx: &mut Context<Self>) {
        self.notice = None;
        self.waiting = None;
        cx.notify();
        if let Some(review) = &self.review {
            if review.read(cx).shows(&opened) {
                review.update(cx, |review, cx| review.show_place(opened.place, cx));
                return;
            }
            if review.read(cx).is_writing(cx) {
                self.waiting = Some(opened);
                return;
            }
        }
        self.open(opened, cx);
    }

    fn open(&mut self, opened: Opened, cx: &mut Context<Self>) {
        self.inbox.update(cx, |inbox, _| inbox.pause());
        let review = cx.new(|cx| Review::open(opened, cx));
        cx.subscribe(&review, |shell, _, _: &ReviewClosed, cx| {
            shell.show_inbox(cx)
        })
        .detach();
        cx.subscribe(&review, |shell, review, chosen: &ComparisonChosen, cx| {
            // Choosing takes a moment, and the reader can start to write in it.
            if review.read(cx).is_writing(cx) {
                review.update(cx, |review, cx| review.ask_to_save(cx));
            } else {
                shell.open(chosen.0.clone(), cx);
            }
        })
        .detach();
        self.review = Some(review);
        cx.notify();
    }

    fn show_inbox(&mut self, cx: &mut Context<Self>) {
        self.review = None;
        self.waiting = None;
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
        let waiting = self.waiting.iter().map(|opened| {
            let text = t!("window.waiting", title = opened.title()).to_string();
            let show = Button::new("show-waiting")
                .primary()
                .small()
                .label(t!("window.show").to_string())
                .on_click(cx.listener(|shell, _, _, cx| {
                    if let Some(opened) = shell.waiting.take() {
                        shell.open(opened, cx);
                    }
                }));
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .px_3()
                .py_1()
                .child(Label::new(text))
                .child(show)
        });
        let page = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .children(notice)
            .children(waiting);
        let view = div().flex_1().min_h_0();
        page.child(match &self.review {
            Some(review) => view.child(review.clone()),
            None => view.child(self.inbox.clone()),
        })
    }
}
