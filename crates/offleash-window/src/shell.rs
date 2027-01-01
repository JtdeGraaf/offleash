mod jumping;
mod restoring;
mod tab_strip;
mod tabs;
#[cfg(test)]
mod tests;
mod together;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, TitleBar};
use gpui_kit::{
    App, AppContext as _, AsyncWindowContext, ClickEvent, Context, Decorations, Entity,
    FocusHandle, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render,
    ScrollHandle, SharedString, Styled as _, Task, WeakEntity, Window, actions, div,
};
use offleash_core::inbox::{Worktree, find_worktree, title_together};
use offleash_core::installation::Installation;
use offleash_core::platform::start_alone;
use offleash_core::sessions::LinkedSession;
use offleash_core::settings::{Settings, SettingsFile};
use offleash_core::window::{WindowLock, WindowRequest, WindowRequests, claim_window};
use rust_i18n::t;

use crate::background::{BackgroundStore, TIME_UNTIL_RETRY, run_in_background};
use crate::error_text::ErrorText as _;
use crate::inbox::{Inbox, PullRequestOpened, TicketOpened, WorktreeOpened};
use crate::jump::Step;
use crate::notice::show_closable_notice;
use crate::notifying::keep_notifying;
use crate::pull_requests::PullRequestReady;
use crate::review::{
    ComparisonChosen, NextReviewWanted, Opened, OpenedFrom, Review, ScreenWanted, WorktreeMoved,
};
use crate::settings_page::{self, SettingsLeft, SettingsPage, UpdatesChosen};
use crate::setup::{RestartAsked, Setup};
use crate::shell::restoring::{RememberedTabs, TabsBefore};
use crate::shell::tabs::Tabs;
use crate::side_panel::SidePanel;
use crate::web_pages::AgentShows;

actions!(
    shell,
    [
        NextTab,
        PreviousTab,
        CloseTab,
        ReopenTab,
        NextForUser,
        ShowSettings
    ]
);

const KEY_CONTEXT: &str = "Shell";

pub fn bind_keys(cx: &mut App) {
    settings_page::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("ctrl-tab", NextTab, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-w", CloseTab, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-t", ReopenTab, Some(KEY_CONTEXT)),
        KeyBinding::new("f8", NextForUser, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-,", ShowSettings, Some(KEY_CONTEXT)),
    ]);
}

/// The whole window: the inbox, and a tab for every open review.
pub struct Shell {
    data_folder: Arc<Path>,
    inbox: Entity<Inbox>,
    /// Null when it is only tried out.
    setup: Option<Entity<Setup>>,
    /// What was chosen to review in each worktree, with the branch it was on then.
    last_choices: HashMap<OpenedFrom, Opened>,
    tabs: Tabs<Entity<Review>>,
    /// What the user closed since the window opened, the last one at the end.
    closed: Vec<ClosedTab>,
    /// The list of reviews that are together, by their number.
    shared_lists: HashMap<usize, Entity<SidePanel>>,
    /// Null until the tabs of the last time are back, so they are never overwritten before that.
    remembered: Option<RememberedTabs>,
    tab_scroll: ScrollHandle,
    focus: FocusHandle,
    /// Null until the user opens them. What they typed there comes back with them.
    settings: Option<Entity<SettingsPage>>,
    settings_tab: SettingsTab,
    notice: Option<SharedString>,
    _listening: Task<()>,
    _notifying: Task<()>,
    /// Null while a new version takes over.
    lock: Option<WindowLock>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Closed,
    /// Another tab is on screen.
    Behind,
    /// In the place of the review or the inbox.
    Shown,
}

/// What the user closed at once.
struct ClosedTab {
    reviews: Vec<(OpenedFrom, Opened)>,
    /// The title of what they were together.
    together: Option<SharedString>,
}

impl Shell {
    pub fn new(
        lock: WindowLock,
        data_folder: Arc<Path>,
        installation: Option<Installation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let inbox = cx.new(|cx| Inbox::new(data_folder.clone(), cx));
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
        cx.subscribe(&inbox, |shell, _, opened: &TicketOpened, cx| {
            let title = title_together(&opened.0).into();
            shell.open_together(title, &opened.0, cx);
        })
        .detach();
        cx.subscribe(&inbox, |shell, _, opened: &PullRequestOpened, cx| {
            let PullRequestReady { worktree, base } = &opened.0;
            let request = WindowRequest {
                base: base.clone(),
                ..WindowRequest::default()
            };
            let opened = Opened::asked(worktree, request);
            // Getting the code can take a while. Whoever went on with something else stays there.
            let is_elsewhere = shell.tabs.shown().is_some() || shell.shows_settings();
            shell.open_asked(worktree, opened, base.is_some(), is_elsewhere, cx);
        })
        .detach();

        let setup =
            installation.map(|installation| Self::set_up(installation, data_folder.clone(), cx));
        let mut shell = Self {
            _listening: Self::listen(data_folder.clone(), window, cx),
            _notifying: keep_notifying(data_folder.clone(), window, cx),
            data_folder,
            inbox,
            setup,
            last_choices: HashMap::new(),
            tabs: Tabs::new(),
            closed: Vec::new(),
            shared_lists: HashMap::new(),
            remembered: None,
            tab_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            settings: None,
            settings_tab: SettingsTab::Closed,
            notice: None,
            lock: Some(lock),
        };
        shell.show_inbox(cx);
        // Everything that changes a tab also draws the window again.
        cx.observe_self(Self::remember_tabs).detach();
        let closing = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            closing
                .update(cx, |shell, cx| shell.can_close(cx))
                .unwrap_or(true)
        });
        shell
    }

    fn set_up(
        installation: Installation,
        data_folder: Arc<Path>,
        cx: &mut Context<Self>,
    ) -> Entity<Setup> {
        let setup = cx.new(|cx| Setup::new(installation, data_folder, cx));
        // The tab bar tells about an outdated version.
        cx.observe(&setup, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&setup, |shell, _, asked: &RestartAsked, cx| {
            shell.restart(asked.0.clone(), cx);
        })
        .detach();
        setup
    }

    /// Never with a comment that isn't saved, just like closing.
    fn restart(&mut self, program: PathBuf, cx: &mut Context<Self>) {
        if !self.can_close(cx) {
            return;
        }
        let Some(lock) = self.lock.take() else {
            return;
        };
        let data_folder = self.data_folder.clone();
        let starting = run_in_background(cx, move || {
            // The new window only opens when no other one has it.
            drop(lock);
            start_alone(&program).map_err(|reason| (reason, claim_window(&data_folder)))
        });
        cx.spawn(async move |shell, cx| {
            let Err((reason, lock)) = starting.await else {
                cx.update(|cx| cx.quit());
                return;
            };
            let _ = shell.update(cx, |shell, cx| {
                shell.lock = lock.ok().flatten();
                let text = t!("window.not_restarted", reason = reason).to_string();
                shell.notice = Some(text.into());
                cx.notify();
            });
        })
        .detach();
    }

    /// Does what other programs ask for, starting with what this window was opened for.
    fn listen(data_folder: Arc<Path>, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |shell, cx| {
            let (settings, requests) = loop {
                let folder = data_folder.clone();
                let opened = run_in_background(cx, move || open_requests(&folder)).await;
                let problem = opened.as_ref().err().map(|reason| {
                    let text = t!("window.not_reachable", reason = reason).to_string();
                    SharedString::from(text)
                });
                let told = shell.update(cx, |shell, cx| {
                    shell.notice = problem;
                    cx.notify();
                });
                match (told, opened) {
                    (Err(_), _) => return,
                    (Ok(()), Ok(opened)) => break opened,
                    // The user can take the mistake out of the settings in the meantime.
                    (Ok(()), Err(_)) => cx.background_executor().timer(TIME_UNTIL_RETRY).await,
                }
            };
            let refresh_time = Duration::from_millis(settings.refresh_milliseconds);
            let Ok(requests) = cx.update(|_, cx| BackgroundStore::new(requests, cx)) else {
                return;
            };
            let before = TabsBefore::read(data_folder, settings.clone(), cx).await;
            let restored = shell.update(cx, |shell, cx| shell.restore_tabs(before, cx));
            let Ok(mut shown_before) = restored else {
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
                // What this window was opened for goes before what was on screen the last time.
                if let Some(review) = shown_before.take() {
                    let _ = shell.update(cx, |shell, cx| shell.show_restored(&review, cx));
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
                let folders = [folder].into_iter().chain(request.together.clone());
                let folders: Vec<PathBuf> = folders.collect();
                let finding = run_in_background(cx, move || {
                    let found = folders
                        .iter()
                        .map(|folder| find_worktree(folder, &settings));
                    found.collect::<Result<Vec<_>, _>>()
                });
                Some(finding.await)
            }
            None => None,
        };
        let answered = shell.update_in(cx, |shell, window, cx| {
            // Whoever asks an AI tool for a review is in the window of that tool.
            let is_reading = window.is_window_active() && shell.tabs.shown().is_some();
            window.activate_window();
            match found {
                Some(Ok(worktrees)) => {
                    let has_own_base = request.base.is_some();
                    let opened = Opened::asked(&worktrees[0], request);
                    shell.open_asked(&worktrees[0], opened, has_own_base, is_reading, cx);
                    if worktrees.len() > 1 {
                        shell.join_asked(&worktrees, is_reading, cx);
                    }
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
            Some(index) if self.has_to_open_again(index, cx) => {
                self.replace(index, opened, cx);
                index
            }
            Some(index) if is_reading && self.is_writing_in(index, cx) => {
                if let Some(place) = opened.place {
                    let text = t!("window.asked_to_show", path = place.path());
                    self.notice = Some(text.to_string().into());
                }
                index
            }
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

    /// Such as after the worktree was made again.
    fn has_to_open_again(&self, index: usize, cx: &App) -> bool {
        let review = self.tabs.reviews()[index].review.read(cx);
        review.has_ended(cx) && !review.is_writing(cx)
    }

    /// On screen, so another page would take the keys away.
    fn is_writing_in(&self, index: usize, cx: &App) -> bool {
        self.tabs.shown() == Some(index)
            && self.tabs.reviews()[index].review.read(cx).is_writing(cx)
    }

    fn open(&self, opened: Opened, cx: &mut Context<Self>) -> Entity<Review> {
        let review = cx.new(|cx| Review::open(opened, self.data_folder.clone(), cx));
        // The tab shows the session and the branch.
        cx.observe(&review, |shell, _, cx| {
            shell.share_lists(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&review, |shell, review, _: &ScreenWanted, cx| {
            let index = shell.tabs.find(|open| open.review == review);
            if index.is_some() {
                shell.show(index, cx);
            }
        })
        .detach();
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
        cx.subscribe(&review, |shell, _, _: &NextReviewWanted, cx| {
            shell.show_next_for_user(cx);
        })
        .detach();
        cx.subscribe(&review, |shell, review, shows: &AgentShows, cx| {
            let shown = shell.tabs.shown();
            let Some(index) = shell.tabs.find(|open| open.review == review) else {
                return;
            };
            if shown == Some(index) {
                return;
            }
            // What the user reads stays, just as when an agent opens a review.
            if shows.is_reading && shown.is_some() {
                shell.tabs.mark_unseen(index);
                cx.notify();
            } else {
                shell.show_review(index, cx);
            }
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

    fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.settings.get_or_insert_with(|| {
            let page = cx.new(|cx| SettingsPage::new(&self.data_folder, window, cx));
            cx.subscribe(&page, |shell, _, _: &SettingsLeft, cx| {
                shell.close_settings(cx);
            })
            .detach();
            cx.subscribe(&page, |shell, _, chosen: &UpdatesChosen, cx| {
                if let Some(setup) = &shell.setup {
                    setup.update(cx, |setup, cx| setup.look_for_updates_again(chosen.0, cx));
                }
            })
            .detach();
            page
        });
        page.update(cx, |page, cx| page.enter(cx));
        self.settings_tab = SettingsTab::Shown;
        cx.notify();
    }

    fn shows_settings(&self) -> bool {
        self.settings_tab == SettingsTab::Shown
    }

    /// Their tab stays.
    fn leave_settings(&mut self, cx: &mut Context<Self>) {
        if !self.shows_settings() {
            return;
        }
        self.settings_tab = SettingsTab::Behind;
        if let Some(page) = &self.settings {
            page.update(cx, |page, cx| page.leave(cx));
        }
    }

    /// Back to what was on screen before them.
    fn close_settings(&mut self, cx: &mut Context<Self>) {
        if self.shows_settings() {
            self.show(self.tabs.shown(), cx);
        }
        self.settings_tab = SettingsTab::Closed;
        cx.notify();
    }

    /// Null for the inbox.
    fn show(&mut self, shown: Option<usize>, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        self.tabs.show(shown);
        self.inbox.update(cx, |inbox, cx| match shown {
            Some(_) => inbox.pause(cx),
            None => inbox.keep_reading(cx),
        });
        for (index, open) in self.tabs.reviews().iter().enumerate() {
            let is_on_screen = shown == Some(index);
            open.review
                .update(cx, |review, cx| review.set_on_screen(is_on_screen, cx));
        }
        if let Some(shown) = shown {
            let mut strip = self.tabs.in_strip().into_iter();
            if let Some(tab) = strip.position(|tab| tab.contains(&shown)) {
                self.tab_scroll.scroll_to_item(tab);
            }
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

    /// With all reviews that are in the same tab. Never with a comment that isn't saved.
    fn close_review(&mut self, index: usize, cx: &mut Context<Self>) {
        let tab = self.tabs.tab_of(index);
        let mut reviews = tab.clone();
        let is_writing = |index: &usize| self.tabs.reviews()[*index].review.read(cx).is_writing(cx);
        if let Some(writing) = reviews.find(is_writing) {
            self.show_review(writing, cx);
            self.ask_to_save(writing, cx);
            return;
        }
        let closed = self.tabs.reviews()[tab.clone()].iter();
        let closed = closed.map(|open| (open.from.clone(), open.review.read(cx).opened().clone()));
        let together = self.tabs.reviews()[index].together.as_ref();
        self.closed.push(ClosedTab {
            reviews: closed.collect(),
            together: together.map(|together| together.title.clone()),
        });
        for index in tab.rev() {
            self.tabs.close(index);
        }
        // Also when it was another one: the focus was on its button.
        self.show(self.tabs.shown(), cx);
    }

    fn reopen_review(&mut self, cx: &mut Context<Self>) {
        let Some(closed) = self.closed.pop() else {
            return;
        };
        let reviews = closed.reviews.into_iter().map(|(from, opened)| {
            let known = self.tabs.find(|open| open.review.read(cx).shows(&opened));
            known.unwrap_or_else(|| {
                let review = self.open(opened, cx);
                self.tabs.add(from, review)
            })
        });
        let reviews: Vec<usize> = reviews.collect();
        match closed.together {
            Some(title) => self.put_together(title, &reviews, reviews.first().copied(), cx),
            None => self.show(reviews.first().copied(), cx),
        }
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
        let has_review = self.tabs.shown().is_some() && !self.shows_settings();
        if !has_review && !self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        let close = cx.listener(|shell, _, _, cx| {
            shell.notice = None;
            cx.notify();
        });
        let notice = self.notice.as_ref();
        let notice =
            notice.map(|text| show_closable_notice("close-window-notice", text, cx, close));
        let shown = self.tabs.shown().map(|shown| &self.tabs.reviews()[shown]);
        let shown = shown.map(|open| open.review.clone());
        let settings = self.settings.as_ref().filter(|_| self.shows_settings());
        let shown = shown.filter(|_| settings.is_none());
        // Some Linux desktops, such as GNOME, leave the title bar to the program.
        let has_no_title_bar = matches!(window.window_decorations(), Decorations::Client { .. });
        let title_bar = has_no_title_bar.then(|| {
            // Its own button would close the window without asking.
            let close = cx.listener(|shell, _: &ClickEvent, window, cx| {
                if shell.can_close(cx) {
                    window.remove_window();
                }
            });
            TitleBar::new()
                .on_close_window(close)
                .child(t!("app.name").to_string())
        });
        let page = div()
            .flex()
            .flex_col()
            .size_full()
            .children(title_bar)
            .child(self.show_tabs(cx));
        let page = page.children(notice).child(match &shown {
            Some(review) => div().flex_1().min_h_0().child(review.clone()),
            None => {
                let page = div().flex_1().min_h_0();
                match settings {
                    Some(settings) => page.child(settings.clone()),
                    None => page.child(self.inbox.clone()),
                }
            }
        });
        let page = match &shown {
            Some(review) => review.update(cx, |review, cx| review.with_keys(page, cx)),
            None => page,
        };
        div()
            .size_full()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|shell, _: &NextTab, _, cx| {
                shell.show(shell.tabs.next(Step::Next), cx);
            }))
            .on_action(cx.listener(|shell, _: &PreviousTab, _, cx| {
                shell.show(shell.tabs.next(Step::Previous), cx);
            }))
            .on_action(cx.listener(|shell, _: &NextForUser, _, cx| shell.show_next_for_user(cx)))
            .on_action(cx.listener(|shell, _: &ReopenTab, _, cx| shell.reopen_review(cx)))
            .on_action(cx.listener(|shell, _: &ShowSettings, window, cx| {
                shell.show_settings(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &CloseTab, _, cx| {
                if shell.shows_settings() {
                    shell.close_settings(cx);
                } else if let Some(shown) = shell.tabs.shown() {
                    shell.close_review(shown, cx);
                }
            }))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .relative()
            .child(page)
            .children(self.setup.clone())
    }
}
