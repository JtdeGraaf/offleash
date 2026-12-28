//! Lets an agent open, use and close the pages. The user sees all of it, and says yes to what runs, just as without one.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{AsyncApp, Context, Entity, EventEmitter, Window};
use offleash_core::comments::{Side, WorktreeKey};
use offleash_core::look::Source;
use offleash_core::page_requests::{
    OpenPages as WantedPages, PageAnswer, PageRequest, PageRequests, SeenPage, Versions,
};
use offleash_core::running::RunningError;
use offleash_core::settings::{PageWidth, SettingsFile, WebApp};
use offleash_core::trust::Trust;
use offleash_core::version::Version;
use offleash_core::web_apps::acting::Action;
use offleash_core::web_apps::shots::ShotPart;
use offleash_core::web_apps::{Followed, PageProblem, Sides};

use crate::background::{BackgroundStore, TIME_UNTIL_RETRY, run_in_background};
use crate::web_pages::WebPages;
use crate::web_pages::following::Following;
use crate::web_pages::live_page::ShownPage;
use crate::web_pages::pictures::Shown;
use crate::web_pages::using::{OpenPages, UsedPages};

/// An agent shows something here. Whether the user was reading something in Offleash, which should stay then.
pub struct AgentShows {
    pub is_reading: bool,
}

impl EventEmitter<AgentShows> for WebPages {}

/// What agents asked and still wait for.
#[derive(Default)]
pub(in crate::web_pages) struct Asked {
    /// Null until the pages can be asked for.
    requests: Option<Rc<BackgroundStore<PageRequests>>>,
    /// How to show the pages as soon as they are open.
    wanted: Option<WantedPages>,
    waiting_for_pages: Vec<i64>,
    waiting_for_test: Vec<i64>,
}

type OpenedRequests = (WorktreeKey, PageRequests, Duration);

fn open_requests(pages: &Source) -> Option<OpenedRequests> {
    let settings = SettingsFile::in_folder(&pages.data_folder).read().ok()?;
    let requests = PageRequests::open(&pages.data_folder).ok()?;
    let pause = Duration::from_millis(settings.refresh_milliseconds);
    Some((WorktreeKey::find(&pages.root)?, requests, pause))
}

fn no_steps() -> Sides<Option<Followed>> {
    Sides {
        before: None,
        now: None,
    }
}

async fn see(
    page: &Option<Entity<ShownPage>>,
    app: &WebApp,
    most_letters: usize,
    cx: &mut AsyncApp,
) -> Option<SeenPage> {
    let page = page.as_ref()?;
    let reading = page.read_with(cx, |page, _| page.read_text(most_letters));
    let text = match reading {
        Some(reading) => reading.await,
        // Nothing can be read then.
        None => String::new(),
    };
    // After reading, because the page can still be going somewhere before it.
    Some(page.read_with(cx, |page, _| page.describe_for_agent(app, text)))
}

impl WebPages {
    /// Only for the code that is worked on, because an agent doesn't know about other versions that the user looks at.
    pub(in crate::web_pages) fn listen_to_agents(&self, cx: &mut Context<Self>) {
        if self.source.version != Version::Worktree {
            return;
        }
        let source = self.source.clone();
        cx.spawn(async move |pages, cx| {
            let (worktree, requests, pause) = loop {
                let source = source.clone();
                match run_in_background(cx, move || open_requests(&source)).await {
                    Some(opened) => break opened,
                    // The user can take a mistake out of the settings in the meantime.
                    None => cx.background_executor().timer(TIME_UNTIL_RETRY).await,
                }
                if pages.upgrade().is_none() {
                    return;
                }
            };
            let requests = Rc::new(cx.update(|cx| BackgroundStore::new(requests, cx)));
            let shared = requests.clone();
            let kept = pages.update(cx, |pages, _| pages.asked.requests = Some(shared));
            if kept.is_err() {
                return;
            }
            let mut known_version = None;
            loop {
                // First it has to be known which app it is about.
                let Ok(is_ready) = pages.update(cx, |pages, _| pages.apps.is_some()) else {
                    return;
                };
                if is_ready {
                    let worktree = worktree.clone();
                    let taking = requests.run(move |requests| {
                        // A database that is busy for a moment gets another try.
                        let version = requests.version().ok()?;
                        let is_same = Some(version) == known_version;
                        let taken = (!is_same).then(|| requests.take(&worktree).ok());
                        Some((version, taken.unwrap_or_default()?))
                    });
                    if let Some((version, taken)) = taking.await {
                        known_version = Some(version);
                        for (id, request) in taken {
                            let window = cx.update(|cx| cx.windows().first().copied());
                            let Some(window) = window else {
                                return;
                            };
                            // The review can be closed by now.
                            let _ = window.update(cx, |_, window, cx| {
                                pages.update(cx, |pages, cx| {
                                    pages.do_for_agent(id, request, window, cx);
                                })
                            });
                        }
                    }
                }
                cx.background_executor().timer(pause).await;
            }
        })
        .detach();
    }

    fn do_for_agent(
        &mut self,
        id: i64,
        request: PageRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            PageRequest::Look => self.look_for_agent(id, cx),
            PageRequest::Close => {
                self.stop_using(cx);
                self.tell(id, &PageAnswer::Closed);
            }
            PageRequest::ShowProposal => {
                self.show_to_user(window, cx);
                match (&self.setting_up, &self.app) {
                    (Some(list), _) => list.update(cx, |list, cx| list.read_again(cx)),
                    (None, Some(app)) => self.set_up(app.repository.clone(), cx),
                    (None, None) => {}
                }
                self.tell(id, &PageAnswer::Told);
            }
            PageRequest::Open(wanted) => self.open_for_agent(id, wanted, window, cx),
            PageRequest::Act(versions, action) => self.act_for_agent(id, versions, action, cx),
            PageRequest::TakePicture(is_whole) => {
                self.take_picture_for_agent(id, is_whole, window, cx);
            }
            PageRequest::Test(folder) => self.test_for_agent(id, folder, window, cx),
        }
    }

    fn show_to_user(&self, window: &Window, cx: &mut Context<Self>) {
        let is_reading = window.is_window_active();
        // The next pages come while the user can be at work in another program.
        if !matches!(self.used, Some(UsedPages::Open(_))) {
            window.activate_window();
        }
        cx.emit(AgentShows { is_reading });
    }

    fn tell(&self, id: i64, answer: &PageAnswer) {
        let mut text = answer.describe();
        // An agent never gets the values of the user, also not in what a program said.
        if let (Some(app), false) = (&self.app, matches!(answer, PageAnswer::Picture(_))) {
            text = app.hide_values(&text);
        }
        if let Some(requests) = &self.asked.requests {
            // The agent stops waiting by itself when this fails.
            drop(requests.run(move |requests| requests.answer(id, &text)));
        }
    }

    fn look_for_agent(&self, id: i64, cx: &mut Context<Self>) {
        match &self.used {
            Some(UsedPages::Open(open)) => return self.see_for_agent(id, open, Vec::new(), cx),
            Some(UsedPages::Opening { .. }) => return self.tell_steps(id, None, cx),
            Some(UsedPages::Problem(reason)) => {
                return self.tell_steps(id, Some(reason.to_string()), cx);
            }
            None => {}
        }
        let list = self.setting_up.as_ref();
        let tested = list.and_then(|list| list.read(cx).last_test());
        if let Some((following, ended)) = tested {
            return self.tell_test(id, following, ended, cx);
        }
        let answer = match (&self.shown, &self.app) {
            (Shown::Question(_), _) => PageAnswer::NeedsYes,
            _ if self.busy_with.is_some() => return self.tell_steps(id, None, cx),
            (_, None) => PageAnswer::NoSetup,
            _ => PageAnswer::Closed,
        };
        self.tell(id, &answer);
    }

    /// `reason` is null while it is still busy.
    fn tell_steps(&self, id: i64, reason: Option<String>, cx: &mut Context<Self>) {
        self.tell_steps_of(id, self.following.clone(), reason, cx);
    }

    fn tell_steps_of(
        &self,
        id: i64,
        following: Option<Entity<Following>>,
        reason: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let looking = following.map(|following| following.read(cx).look(cx));
        cx.spawn(async move |pages, cx| {
            let steps = match looking {
                Some(looking) => looking.await,
                None => no_steps(),
            };
            let answer = match reason {
                Some(reason) => PageAnswer::Failed(reason, steps),
                None => PageAnswer::Busy(steps),
            };
            // The review can be closed by now.
            let _ = pages.update(cx, |pages, _| pages.tell(id, &answer));
        })
        .detach();
    }

    fn see_for_agent(
        &self,
        id: i64,
        open: &OpenPages,
        problems: Vec<(Side, String)>,
        cx: &mut Context<Self>,
    ) {
        let Some(app) = self.app.clone() else {
            return;
        };
        let most_letters = self.programs.read(cx).settings.web.longest_page_text;
        let Sides { before, now } = &open.sides;
        let (before, now) = (before.clone(), now.clone());
        cx.spawn(async move |pages, cx| {
            let seen = Sides {
                before: see(&before, &app, most_letters, cx).await,
                now: see(&now, &app, most_letters, cx).await,
            };
            let answer = if problems.is_empty() {
                PageAnswer::Open(seen)
            } else {
                PageAnswer::NotDone(problems, seen)
            };
            let _ = pages.update(cx, |pages, _| pages.tell(id, &answer));
        })
        .detach();
    }

    fn open_for_agent(
        &mut self,
        id: i64,
        wanted: WantedPages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(app) = &self.app else {
            return self.tell(id, &PageAnswer::NoSetup);
        };
        let first = app.pages.first().cloned().unwrap_or_default();
        self.show_to_user(window, cx);
        if let Some(UsedPages::Open(_)) = &self.used {
            self.setting_up = None;
            if let Some(page) = &wanted.page {
                self.go_to_in_both(page, cx);
            }
            self.show_as_wanted(&wanted, cx);
            return self.look_for_agent(id, cx);
        }
        self.asked.waiting_for_pages.push(id);
        let page = wanted.page.clone().unwrap_or(first);
        self.asked.wanted = Some(wanted);
        self.use_page(page, window, cx);
    }

    /// After the pages opened, or didn't.
    pub(super) fn tell_opened(&mut self, cx: &mut Context<Self>) {
        let is_open = matches!(self.used, Some(UsedPages::Open(_)));
        if let Some(wanted) = self.asked.wanted.take_if(|_| is_open) {
            self.show_as_wanted(&wanted, cx);
        }
        let needs_yes = matches!(self.shown, Shown::Question(_));
        for id in std::mem::take(&mut self.asked.waiting_for_pages) {
            match &self.used {
                Some(_) => self.look_for_agent(id, cx),
                None if needs_yes => self.tell(id, &PageAnswer::NeedsYes),
                None => self.tell(id, &PageAnswer::Stopped),
            }
        }
    }

    /// The user went away from the pages.
    pub(in crate::web_pages) fn tell_stopped(&mut self) {
        self.asked.wanted = None;
        for id in std::mem::take(&mut self.asked.waiting_for_pages) {
            self.tell(id, &PageAnswer::Stopped);
        }
    }

    fn show_as_wanted(&mut self, wanted: &WantedPages, cx: &mut Context<Self>) {
        if let Some(width) = wanted.width {
            let known = &self.programs.read(cx).settings.web.live_widths;
            let known = known.iter().find(|known| known.width == width).cloned();
            let width = (width > 0).then(|| {
                known.unwrap_or_else(|| PageWidth {
                    name: String::new(),
                    width,
                })
            });
            self.choose_width(width, cx);
        }
        if let Some(shown) = wanted.shown {
            let only = match shown {
                Versions::Both => None,
                Versions::Before => Some(Side::Old),
                Versions::Now => Some(Side::New),
            };
            self.show_only(only, cx);
        }
        if let (Some(does_same), Some(UsedPages::Open(open))) = (wanted.does_same, &mut self.used) {
            open.does_same = does_same;
            open.share_mouse(cx);
        }
        cx.notify();
    }

    fn act_for_agent(&self, id: i64, versions: Versions, action: Action, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &self.used else {
            return self.look_for_agent(id, cx);
        };
        let is_wanted = |side| match versions {
            Versions::Both => true,
            Versions::Before => side == Side::Old,
            Versions::Now => side == Side::New,
        };
        let pages = open.all().filter(|(side, _)| is_wanted(*side));
        // Both start before the first one is ready.
        let doing: Vec<_> = pages
            .map(|(side, page)| (side, page.read(cx).act(action.clone())))
            .collect();
        cx.spawn(async move |pages, cx| {
            let mut problems = Vec::new();
            for (side, doing) in doing {
                problems.extend(doing.await.err().map(|reason| (side, reason)));
            }
            let _ = pages.update(cx, |pages, cx| match &pages.used {
                Some(UsedPages::Open(open)) => pages.see_for_agent(id, open, problems, cx),
                // The user closed them in the meantime.
                _ => pages.look_for_agent(id, cx),
            });
        })
        .detach();
    }

    fn take_picture_for_agent(
        &self,
        id: i64,
        is_whole: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let part = if is_whole {
            ShotPart::Whole
        } else {
            ShotPart::Visible
        };
        let Some(taking) = self.save_picture_of(&part, window, cx) else {
            return self.look_for_agent(id, cx);
        };
        cx.spawn(async move |pages, cx| {
            let answer = match taking.await {
                Ok(file) => PageAnswer::Picture(file),
                Err(reason) => PageAnswer::Failed(reason, no_steps()),
            };
            let _ = pages.update(cx, |pages, _| pages.tell(id, &answer));
        })
        .detach();
    }

    /// Runs nothing that the user has to say yes to first.
    fn test_for_agent(&mut self, id: i64, folder: String, window: &Window, cx: &mut Context<Self>) {
        let apps = self.apps.iter().flatten();
        let app = apps.into_iter().find(|app| app.folder == folder).cloned();
        let Some(app) = app else {
            return self.tell(id, &PageAnswer::NoSetup);
        };
        self.show_to_user(window, cx);
        self.app = Some(app);
        let Some(asked) = self.ask_app(cx) else {
            return;
        };
        self.asked.waiting_for_test.push(id);
        let asking = self.running.run(move |apps| {
            let asked = asked.read_settings_again();
            apps.missing_trust(asked.review())
        });
        cx.spawn(async move |pages, cx| {
            let missing = asking.await;
            let _ = pages.update(cx, |pages, cx| pages.start_test(folder, missing, cx));
        })
        .detach();
    }

    fn start_test(
        &mut self,
        folder: String,
        missing: Result<Option<Trust>, RunningError>,
        cx: &mut Context<Self>,
    ) {
        let answer = match missing {
            Err(error) => PageAnswer::Failed(error.to_string(), no_steps()),
            Ok(Some(trust)) => {
                self.setting_up = None;
                self.forget_pictures(cx);
                self.shown = Shown::Question(trust);
                PageAnswer::NeedsYes
            }
            Ok(None) => {
                if let (None, Some(app)) = (&self.setting_up, &self.app) {
                    self.set_up(app.repository.clone(), cx);
                }
                if let Some(list) = &self.setting_up {
                    list.update(cx, |list, cx| list.test_when_read(folder, cx));
                }
                return;
            }
        };
        cx.notify();
        for id in std::mem::take(&mut self.asked.waiting_for_test) {
            self.tell(id, &answer);
        }
    }

    pub(in crate::web_pages) fn tell_tested(&mut self, cx: &mut Context<Self>) {
        for id in std::mem::take(&mut self.asked.waiting_for_test) {
            let list = self.setting_up.as_ref();
            match list.and_then(|list| list.read(cx).last_test()) {
                Some((following, ended)) => self.tell_test(id, following, ended, cx),
                None => self.tell(id, &PageAnswer::Stopped),
            }
        }
    }

    fn tell_test(
        &self,
        id: i64,
        following: Option<Entity<Following>>,
        ended: Option<TestEnd>,
        cx: &mut Context<Self>,
    ) {
        match ended {
            Some(TestEnd::Works(problem)) => self.tell(id, &PageAnswer::Tested(problem)),
            Some(TestEnd::Failed(reason)) => self.tell_steps_of(id, following, Some(reason), cx),
            None => self.tell_steps_of(id, following, None, cx),
        }
    }
}

/// How the test of a setup ended.
pub(in crate::web_pages) enum TestEnd {
    Works(Option<PageProblem>),
    Failed(String),
}
