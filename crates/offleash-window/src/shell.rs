mod tab_strip;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::label::Label;
use gpui_kit::{
    App, AppContext as _, AsyncWindowContext, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, ScrollHandle,
    SharedString, Styled as _, Task, WeakEntity, Window, actions, div,
};
use offleash_core::inbox::{Worktree, find_worktree};
use offleash_core::sessions::LinkedSession;
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::window::{WindowLock, WindowRequest, WindowRequests};
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::inbox::{Inbox, WorktreeOpened};
use crate::review::{ComparisonChosen, Opened, Review, Step};

actions!(shell, [NextTab, PreviousTab, CloseTab]);

const KEY_CONTEXT: &str = "Shell";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-tab", NextTab, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-w", CloseTab, Some(KEY_CONTEXT)),
    ]);
}

/// The whole window: the inbox, and a tab for every open review.
pub struct Shell {
    data_folder: PathBuf,
    inbox: Entity<Inbox>,
    /// What was chosen to review in each worktree, with the branch it was on then.
    last_choices: HashMap<OpenedFrom, Opened>,
    reviews: Vec<OpenReview>,
    /// Which of the reviews is on screen. Null for the inbox.
    shown: Option<usize>,
    tab_scroll: ScrollHandle,
    focus: FocusHandle,
    notice: Option<SharedString>,
    /// About closing the window with a comment that is not saved.
    has_warned: bool,
    _listening: Option<Task<()>>,
    _lock: WindowLock,
}

struct OpenReview {
    from: OpenedFrom,
    review: Entity<Review>,
    /// An AI tool opened it while the user was reading something else.
    is_unseen: bool,
}

/// The worktree that led to a review. With another branch checked out it is about something else.
#[derive(Clone, PartialEq, Eq, Hash)]
struct OpenedFrom {
    folder: PathBuf,
    branch: Option<String>,
}

impl From<&Worktree> for OpenedFrom {
    fn from(worktree: &Worktree) -> Self {
        Self {
            folder: worktree.path.clone(),
            branch: worktree.branch.clone(),
        }
    }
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
            let worktree = &event.0;
            let from = OpenedFrom::from(worktree);
            if let Some(open) = shell.reviews.iter().position(|open| open.from == from) {
                shell.show_review(open, cx);
                return;
            }
            let last_choice = shell.last_choices.get(&from).cloned();
            let opened = last_choice.unwrap_or_else(|| Opened::from(worktree));
            shell.add_review(from, opened, cx);
            shell.show_review(shell.reviews.len() - 1, cx);
        })
        .detach();

        let mut shell = Self {
            data_folder,
            inbox,
            last_choices: HashMap::new(),
            reviews: Vec::new(),
            shown: None,
            tab_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            notice: None,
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
        let mut reviews = self.reviews.iter();
        let Some(unsaved) = reviews.position(|open| open.review.read(cx).is_writing(cx)) else {
            self.has_warned = false;
            return true;
        };
        if self.has_warned {
            return true;
        }
        self.has_warned = true;
        self.show_review(unsaved, cx);
        self.reviews[unsaved]
            .review
            .update(cx, |review, cx| review.ask_to_save(cx));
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
            // Whoever asks an AI tool for a review is in the window of that tool.
            let is_reading = window.is_window_active() && shell.shown.is_some();
            window.activate_window();
            match found {
                Some(Ok(worktree)) => {
                    let has_own_base = request.base.is_some();
                    let opened = Opened::asked(&worktree, request);
                    shell.open_asked(&worktree, opened, has_own_base, is_reading, cx);
                }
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

    fn open_asked(
        &mut self,
        worktree: &Worktree,
        opened: Opened,
        has_own_base: bool,
        is_reading: bool,
        cx: &mut Context<Self>,
    ) {
        self.notice = None;
        cx.notify();
        // What the user chose to compare with stays, unless something else was asked for.
        let known = self.reviews.iter().position(|open| {
            let review = open.review.read(cx);
            review.shows(&opened) || !has_own_base && review.shows_branch(&opened)
        });
        let index = match known {
            Some(index) => {
                let review = &self.reviews[index].review;
                review.update(cx, |review, cx| review.show_place(opened.place, cx));
                index
            }
            None => {
                self.add_review(OpenedFrom::from(worktree), opened, cx);
                self.reviews.len() - 1
            }
        };
        if !is_reading {
            self.show_review(index, cx);
        } else if self.shown != Some(index) {
            self.reviews[index].is_unseen = true;
        }
    }

    fn add_review(&mut self, from: OpenedFrom, opened: Opened, cx: &mut Context<Self>) {
        let review = Self::open(opened, cx);
        self.reviews.push(OpenReview {
            from,
            review,
            is_unseen: false,
        });
    }

    fn open(opened: Opened, cx: &mut Context<Self>) -> Entity<Review> {
        let review = cx.new(|cx| Review::open(opened, cx));
        // The tab shows the session and the branch.
        cx.observe(&review, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&review, |shell, review, chosen: &ComparisonChosen, cx| {
            // Choosing takes a moment, and the reader can start to write in it.
            if review.read(cx).is_writing(cx) {
                review.update(cx, |review, cx| review.ask_to_save(cx));
                return;
            }
            // The tab can be closed in that moment too.
            let mut reviews = shell.reviews.iter_mut();
            let Some(open) = reviews.find(|open| open.review == review) else {
                return;
            };
            let mut choice = chosen.0.clone();
            open.review = Self::open(choice.clone(), cx);
            choice.place = None;
            shell.last_choices.insert(open.from.clone(), choice);
            cx.notify();
        })
        .detach();
        review
    }

    fn show_review(&mut self, index: usize, cx: &mut Context<Self>) {
        self.inbox.update(cx, |inbox, _| inbox.pause());
        self.shown = Some(index);
        let open = &mut self.reviews[index];
        open.is_unseen = false;
        open.review.update(cx, |review, cx| review.take_focus(cx));
        self.tab_scroll.scroll_to_item(index);
        cx.notify();
    }

    fn show_inbox(&mut self, cx: &mut Context<Self>) {
        self.shown = None;
        self.inbox.update(cx, |inbox, cx| inbox.keep_reading(cx));
        cx.notify();
    }

    fn session_in<'a>(&self, index: usize, cx: &'a App) -> Option<&'a LinkedSession> {
        self.reviews.get(index)?.review.read(cx).session()
    }

    /// In the program it runs in.
    fn open_session(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(session) = self.session_in(index, cx).cloned() else {
            return;
        };
        match SettingsFile::in_folder(&self.data_folder).read() {
            Ok(settings) => cx.open_url(&session.link(&settings.session_link)),
            Err(error) => {
                let text = t!("session.not_opened", reason = error.text()).to_string();
                self.notice = Some(text.into());
                cx.notify();
            }
        }
    }

    /// Never with a comment that isn't saved.
    fn close_review(&mut self, index: usize, cx: &mut Context<Self>) {
        let review = self.reviews[index].review.clone();
        if review.read(cx).is_writing(cx) {
            self.show_review(index, cx);
            review.update(cx, |review, cx| review.ask_to_save(cx));
            return;
        }
        self.reviews.remove(index);
        match self.shown {
            Some(shown) if shown > index => self.shown = Some(shown - 1),
            Some(shown) if shown == index && self.reviews.is_empty() => self.show_inbox(cx),
            Some(shown) if shown == index => {
                self.show_review(index.min(self.reviews.len() - 1), cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// The inbox counts as the first tab, and comes after the last one again.
    fn step_tab(&mut self, step: Step, cx: &mut Context<Self>) {
        let tabs = self.reviews.len() + 1;
        let shown = self.shown.map_or(0, |shown| shown + 1);
        let next = match step {
            Step::Next => (shown + 1) % tabs,
            Step::Previous => (shown + tabs - 1) % tabs,
        };
        match next.checked_sub(1) {
            Some(review) => self.show_review(review, cx),
            None => self.show_inbox(cx),
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Without focus somewhere, the keys would do nothing. A review takes it by itself.
        if self.shown.is_none() && !self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        let notice = self.notice.iter().map(|notice| {
            let text = Label::new(notice.clone()).text_color(cx.theme().warning);
            div().flex_none().px_3().py_1().child(text)
        });
        let page = div()
            .flex()
            .flex_col()
            .size_full()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|shell, _: &NextTab, _, cx| shell.step_tab(Step::Next, cx)))
            .on_action(cx.listener(|shell, _: &PreviousTab, _, cx| {
                shell.step_tab(Step::Previous, cx);
            }))
            .on_action(cx.listener(|shell, _: &CloseTab, _, cx| {
                if let Some(shown) = shell.shown {
                    shell.close_review(shown, cx);
                }
            }))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.show_tabs(cx))
            .children(notice);
        let view = div().flex_1().min_h_0();
        page.child(match self.shown {
            Some(shown) => view.child(self.reviews[shown].review.clone()),
            None => view.child(self.inbox.clone()),
        })
    }
}
