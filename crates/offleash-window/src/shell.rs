mod tab_strip;
mod tabs;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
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

use crate::background::{BackgroundStore, run_in_background};
use crate::error_text::ErrorText as _;
use crate::inbox::{Inbox, PullRequestOpened, WorktreeOpened};
use crate::review::{ComparisonChosen, Opened, OpenedFrom, Review, Step, WorktreeMoved};
use crate::shell::tabs::Tabs;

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
    data_folder: Arc<Path>,
    inbox: Entity<Inbox>,
    /// What was chosen to review in each worktree, with the branch it was on then.
    last_choices: HashMap<OpenedFrom, Opened>,
    tabs: Tabs<Entity<Review>>,
    tab_scroll: ScrollHandle,
    focus: FocusHandle,
    notice: Option<SharedString>,
    _listening: Task<()>,
    _lock: WindowLock,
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
        data_folder: Arc<Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let inbox = cx.new(|_| Inbox::new(data_folder.clone()));
        cx.subscribe(&inbox, |shell, _, event: &WorktreeOpened, cx| {
            let worktree = &event.0;
            let from = OpenedFrom::from(worktree);
            if let Some(open) = shell.tabs.find(|open| open.from == from) {
                shell.show_review(open, cx);
                return;
            }
            let last_choice = shell.last_choices.get(&from).cloned();
            let opened = last_choice.unwrap_or_else(|| Opened::from(worktree));
            let index = shell.tabs.add(from, shell.open(opened, cx));
            shell.show_review(index, cx);
        })
        .detach();
        cx.subscribe(&inbox, |shell, _, event: &PullRequestOpened, cx| {
            shell.open_pull_request(event, cx);
        })
        .detach();

        let mut shell = Self {
            _listening: Self::listen(data_folder.clone(), window, cx),
            data_folder,
            inbox,
            last_choices: HashMap::new(),
            tabs: Tabs::new(),
            tab_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            notice: None,
            _lock: lock,
        };
        shell.show_inbox(cx);
        let closing = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            closing
                .update(cx, |shell, cx| shell.can_close(cx))
                .unwrap_or(true)
        });
        shell
    }

    fn open_pull_request(&mut self, event: &PullRequestOpened, cx: &mut Context<Self>) {
        let (folder, place) = (event.folder.clone(), event.place.clone());
        let opened = Opened::at_place(folder.clone(), event.branch.clone(), place);
        let known = self.tabs.find(|open| open.review.read(cx).shows(&opened));
        let index = known.unwrap_or_else(|| {
            let from = opened.checked_out().unwrap_or_else(|| OpenedFrom {
                folder,
                branch: Some(event.branch.clone()),
            });
            self.tabs.add(from, self.open(opened, cx))
        });
        self.show_review(index, cx);
    }

    /// Does what other programs ask for, starting with what this window was opened for.
    fn listen(data_folder: Arc<Path>, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |shell, cx| {
            let opened = run_in_background(cx, move || open_requests(&data_folder)).await;
            let (settings, requests) = match opened {
                Ok(opened) => opened,
                Err(reason) => {
                    let _ = shell.update(cx, |shell, cx| {
                        let text = t!("window.not_reachable", reason = reason).to_string();
                        shell.notice = Some(text.into());
                        cx.notify();
                    });
                    return;
                }
            };
            let refresh_time = Duration::from_millis(settings.refresh_milliseconds);
            let Ok(requests) = cx.update(|_, cx| BackgroundStore::new(requests, cx)) else {
                return;
            };
            let mut known_version = None;
            loop {
                let taken = requests.run(move |requests| {
                    // A database that is busy for a moment gets another try.
                    let version = requests.version().ok();
                    let asked = (version != known_version).then(|| requests.take().ok());
                    Some((version, asked.flatten()?))
                });
                if let Some((version, asked)) = taken.await {
                    known_version = version;
                    for request in asked {
                        if !Self::answer(request, settings.clone(), &shell, cx).await {
                            return;
                        }
                    }
                }
                cx.background_executor().timer(refresh_time).await;
            }
        })
    }

    /// The first try with a comment that isn't saved only warns. The second one closes, unless there is new text by
    /// then, or another comment that wasn't warned about.
    fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        let unsaved = self.tabs.find(|open| {
            let review = open.review.read(cx);
            review.is_writing(cx) && !review.has_tried_to_leave(cx)
        });
        let Some(unsaved) = unsaved else {
            return true;
        };
        self.show_review(unsaved, cx);
        self.ask_to_save(unsaved, cx);
        false
    }

    fn ask_to_save(&self, index: usize, cx: &mut Context<Self>) {
        let review = &self.tabs.reviews()[index].review;
        review.update(cx, |review, cx| review.ask_to_save(cx));
    }

    /// False when the window is gone.
    async fn answer(
        request: WindowRequest,
        settings: Settings,
        shell: &WeakEntity<Self>,
        cx: &mut AsyncWindowContext,
    ) -> bool {
        let found = match request.worktree.clone() {
            Some(folder) => {
                Some(run_in_background(cx, move || find_worktree(&folder, &settings)).await)
            }
            None => None,
        };
        let answered = shell.update_in(cx, |shell, window, cx| {
            // Whoever asks an AI tool for a review is in the window of that tool.
            let is_reading = window.is_window_active() && shell.tabs.shown().is_some();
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
        let known = self.tabs.find(|open| {
            let review = open.review.read(cx);
            review.shows(&opened) || !has_own_base && review.shows_branch(&opened)
        });
        let index = match known {
            Some(index) => {
                let review = &self.tabs.reviews()[index].review;
                review.update(cx, |review, cx| review.show_place(opened.place, cx));
                index
            }
            None => {
                let review = self.open(opened, cx);
                self.tabs.add(OpenedFrom::from(worktree), review)
            }
        };
        if !is_reading {
            self.show_review(index, cx);
        } else {
            self.tabs.mark_unseen(index);
        }
    }

    fn open(&self, opened: Opened, cx: &mut Context<Self>) -> Entity<Review> {
        let review = cx.new(|cx| Review::open(opened, self.data_folder.clone(), cx));
        // The tab shows the session and the branch.
        cx.observe(&review, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&review, |shell, review, chosen: &ComparisonChosen, cx| {
            // The tab can be closed while the choice was looked up.
            let Some(index) = shell.tabs.find(|open| open.review == review) else {
                return;
            };
            // The reader can start to write in that moment too.
            if review.read(cx).is_writing(cx) {
                shell.ask_to_save(index, cx);
                return;
            }
            let from = shell.replace(index, chosen.0.clone(), cx);
            let mut choice = chosen.0.clone();
            choice.place = None;
            shell.last_choices.insert(from, choice);
        })
        .detach();
        cx.subscribe(&review, |shell, review, moved: &WorktreeMoved, cx| {
            let Some(index) = shell.tabs.find(|open| open.review == review) else {
                return;
            };
            let same = shell
                .tabs
                .find(|open| open.review != review && open.review.read(cx).shows(&moved.0));
            if let Some(same) = same {
                shell.tabs.close_for(index, same);
                shell.show(shell.tabs.shown(), cx);
                return;
            }
            let from = shell.replace(index, moved.0.clone(), cx);
            // What was chosen there earlier is not what is on screen now.
            shell.last_choices.remove(&from);
        })
        .detach();
        review
    }

    /// Opens something else in the same tab. Gives back the worktree the tab is about now.
    fn replace(&mut self, index: usize, opened: Opened, cx: &mut Context<Self>) -> OpenedFrom {
        // A branch that is not checked out is still looked at from the same worktree.
        let from = opened
            .checked_out()
            .unwrap_or_else(|| self.tabs.reviews()[index].from.clone());
        let review = self.open(opened, cx);
        self.tabs.replace(index, from.clone(), review);
        if self.tabs.shown() == Some(index) {
            self.show_review(index, cx);
        }
        cx.notify();
        from
    }

    fn show_review(&mut self, index: usize, cx: &mut Context<Self>) {
        self.show(Some(index), cx);
    }

    fn show_inbox(&mut self, cx: &mut Context<Self>) {
        self.show(None, cx);
    }

    /// Null for the inbox.
    fn show(&mut self, shown: Option<usize>, cx: &mut Context<Self>) {
        self.tabs.show(shown);
        self.inbox.update(cx, |inbox, cx| match shown {
            Some(_) => inbox.pause(),
            None => inbox.keep_reading(cx),
        });
        for (index, open) in self.tabs.reviews().iter().enumerate() {
            let is_on_screen = shown == Some(index);
            open.review
                .update(cx, |review, cx| review.set_on_screen(is_on_screen, cx));
        }
        if let Some(shown) = shown {
            self.tab_scroll.scroll_to_item(shown);
        }
        cx.notify();
    }

    fn session_in<'a>(&self, index: usize, cx: &'a App) -> Option<&'a LinkedSession> {
        self.tabs.reviews().get(index)?.review.read(cx).session()
    }

    /// In the program it runs in.
    fn open_session(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(session) = self.session_in(index, cx).cloned() else {
            return;
        };
        let settings = SettingsFile::in_folder(&self.data_folder);
        let reading = run_in_background(cx, move || settings.read());
        cx.spawn(async move |shell, cx| {
            let settings = reading.await;
            let _ = shell.update(cx, |shell, cx| match settings {
                Ok(settings) => cx.open_url(&session.link(&settings.session_link)),
                Err(error) => {
                    let text = t!("session.not_opened", reason = error.text()).to_string();
                    shell.notice = Some(text.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Never with a comment that isn't saved.
    fn close_review(&mut self, index: usize, cx: &mut Context<Self>) {
        let is_writing = self.tabs.reviews()[index].review.read(cx).is_writing(cx);
        if is_writing {
            self.show_review(index, cx);
            self.ask_to_save(index, cx);
            return;
        }
        let was_shown = self.tabs.shown() == Some(index);
        self.tabs.close(index);
        if was_shown {
            self.show(self.tabs.shown(), cx);
        }
        cx.notify();
    }
}

/// The reason is for the reader.
fn open_requests(data_folder: &Path) -> Result<(Settings, WindowRequests), String> {
    let settings = SettingsFile::in_folder(data_folder).read();
    let requests = WindowRequests::open(data_folder);
    Ok((
        settings.map_err(|error| error.text())?,
        requests.map_err(|error| error.text())?,
    ))
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Without focus somewhere, the keys would do nothing. A review takes it by itself.
        if self.tabs.shown().is_none() && !self.focus.contains_focused(window, cx) {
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
            .on_action(cx.listener(|shell, _: &NextTab, _, cx| {
                shell.show(shell.tabs.next(Step::Next), cx);
            }))
            .on_action(cx.listener(|shell, _: &PreviousTab, _, cx| {
                shell.show(shell.tabs.next(Step::Previous), cx);
            }))
            .on_action(cx.listener(|shell, _: &CloseTab, _, cx| {
                if let Some(shown) = shell.tabs.shown() {
                    shell.close_review(shown, cx);
                }
            }))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.show_tabs(cx))
            .children(notice);
        let view = div().flex_1().min_h_0();
        page.child(match self.tabs.shown() {
            Some(shown) => view.child(self.tabs.reviews()[shown].review.clone()),
            None => view.child(self.inbox.clone()),
        })
    }
}
