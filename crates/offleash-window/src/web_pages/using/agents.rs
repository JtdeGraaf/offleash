//! Lets an agent open, use and close the pages. The user sees all of it, and says yes to what runs, just as without one.

use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{App, AsyncApp, Context, Entity, EventEmitter, Window};
use offleash_core::comments::{Side, WorktreeKey};
use offleash_core::look::Source;
use offleash_core::page_requests::{
    PageAnswer, PageRequest, PageRequests, SeenPage, Versions, WantedPages, WantedPicture,
    WhyClosed,
};
use offleash_core::running::progress::{Followed, Sides};
use offleash_core::settings::{PageWidth, SettingsFile, WebApp};
use offleash_core::version::Version;
use offleash_core::web_apps::PageProblem;
use offleash_core::web_apps::acting::Action;
use offleash_core::web_apps::looking::{Looked, Looking};
use offleash_core::web_apps::shots::ShotPart;

use crate::background::{BackgroundStore, TIME_UNTIL_RETRY, run_in_background};
use crate::following::Following;
use crate::web_pages::deployed::read_commit;
use crate::web_pages::live_page::ShownPage;
use crate::web_pages::pictures::Shown;
use crate::web_pages::using::{OpenPages, UsedPages};
use crate::web_pages::{WebAppList, WebPages};

/// An agent shows something here. Whether the user was reading something in Offleash, which should stay then.
pub struct AgentShows {
    pub is_reading: bool,
}

impl EventEmitter<AgentShows> for WebPages {}

/// What agents asked and still wait for.
#[derive(Default)]
pub(in crate::web_pages) struct AgentRequests {
    /// Null until the pages can be asked for.
    requests: Option<Rc<BackgroundStore<PageRequests>>>,
    /// How to show the pages as soon as they are open.
    wanted: Option<WantedPages>,
    /// With what each wants to know then.
    waiting_for_pages: Vec<(i64, Looking)>,
    waiting_for_test: Vec<i64>,
    /// Null when the pages were not open before.
    pub(in crate::web_pages) why_closed: Option<WhyClosed>,
    /// Addresses of deployed versions in which the user lets an agent click and type, for this review.
    pub(in crate::web_pages) may_use: Vec<String>,
    /// Those that an agent waits for. The user sees the question.
    pub(in crate::web_pages) wants_to_use: Vec<String>,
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

/// What an agent wants to know of the pages.
#[derive(Clone)]
struct Wish {
    looking: Looking,
    /// Otherwise it gets all of it again.
    only_changes: bool,
}

/// Starts reading right away, so both versions are read at the same time.
fn see(
    page: Option<Entity<ShownPage>>,
    app: WebApp,
    side: Side,
    source: Source,
    wish: Wish,
    cx: &App,
) -> impl Future<Output = Option<SeenPage>> + use<> {
    let looking = wish.looking.clone();
    let reading = page.as_ref().and_then(|page| page.read(cx).look(looking));
    let mut cx = cx.to_async();
    async move {
        let page = page?;
        let looked = match reading {
            Some(reading) => reading.await,
            None => None,
        };
        Some(describe(&page, &app, side, &source, wish, looked, &mut cx).await)
    }
}

async fn describe(
    page: &Entity<ShownPage>,
    app: &WebApp,
    side: Side,
    source: &Source,
    wish: Wish,
    looked: Option<Looked>,
    cx: &mut AsyncApp,
) -> SeenPage {
    let deployed = match cx.update(|cx| read_commit(page, app, side, source, cx)) {
        Some(reading) => Some(reading.await),
        None => None,
    };
    // After reading, because the page can still be going somewhere before it.
    page.update(cx, |page, _| {
        let Wish {
            looking,
            only_changes,
        } = wish;
        page.describe_for_agent(app, side, deployed, looking, looked, only_changes)
    })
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
            let kept = pages.update(cx, |pages, _| pages.agents.requests = Some(shared));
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
            PageRequest::Look(looking) => self.look_for_agent(id, looking, cx),
            PageRequest::Close => {
                self.stop_using(cx);
                self.agents.why_closed = Some(WhyClosed::ByAgent);
                self.tell(id, &PageAnswer::Closed(Some(WhyClosed::ByAgent)), cx);
            }
            PageRequest::ShowProposal => {
                self.show_to_user(window, cx);
                match (&self.setting_up, &self.app) {
                    (Some(list), _) => list.update(cx, |list, cx| list.read_again(cx)),
                    (None, Some(app)) => self.set_up(app.repository.clone(), cx),
                    (None, None) => {}
                }
                self.tell(id, &PageAnswer::Told, cx);
            }
            PageRequest::Open(wanted, looking) => {
                self.open_for_agent(id, wanted, looking, window, cx);
            }
            PageRequest::Act(versions, action, looking) => {
                self.act_for_agent(id, versions, action, looking, cx);
            }
            PageRequest::TakePicture(wanted) => {
                self.take_picture_for_agent(id, wanted, window, cx);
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

    fn tell(&self, id: i64, answer: &PageAnswer, cx: &App) {
        let apps = self.apps.iter().flatten().chain(&self.app);
        let text = answer.describe(apps, self.programs.read(cx).settings.web.longest_page_text);
        if let Some(requests) = &self.agents.requests {
            // The agent stops waiting by itself when this fails.
            drop(requests.run(move |requests| requests.answer(id, &text)));
        }
    }

    fn look_for_agent(&self, id: i64, looking: Looking, cx: &mut Context<Self>) {
        match &self.used {
            Some(UsedPages::Open(open)) if open.has_ended(cx) => {
                let stopped = Some(WhyClosed::BrowserStopped);
                return self.tell(id, &PageAnswer::Closed(stopped), cx);
            }
            Some(UsedPages::Open(open)) => {
                let wish = Wish {
                    looking,
                    only_changes: false,
                };
                return self.see_for_agent(id, open, wish, PageAnswer::Open, cx);
            }
            Some(UsedPages::Opening { .. }) => return self.tell_steps(id, None, cx),
            Some(UsedPages::Problem(reason)) => {
                return self.tell_steps(id, Some(reason.to_string()), cx);
            }
            None => {}
        }
        let list = self.setting_up.as_ref().or(self.left_setup.as_ref());
        let tested = list.and_then(|list| list.read(cx).last_test());
        if let Some((following, ended)) = tested {
            return self.tell_test(id, following, ended, cx);
        }
        let answer = match (&self.shown, &self.app) {
            (Shown::Question(_), _) => PageAnswer::NeedsYes,
            _ if self.busy_with.is_some() => return self.tell_steps(id, None, cx),
            (_, None) => PageAnswer::NoSetup,
            _ => PageAnswer::Closed(self.agents.why_closed),
        };
        self.tell(id, &answer, cx);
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
            let _ = pages.update(cx, |pages, cx| pages.tell(id, &answer, cx));
        })
        .detach();
    }

    fn see_for_agent(
        &self,
        id: i64,
        open: &OpenPages,
        wish: Wish,
        answer: impl FnOnce(Sides<Option<SeenPage>>) -> PageAnswer + 'static,
        cx: &mut Context<Self>,
    ) {
        let see = |page: &Option<_>, side| {
            let (app, source) = (open.app.clone(), self.source.clone());
            see(page.clone(), app, side, source, wish.clone(), cx)
        };
        let before = see(&open.sides.before, Side::Old);
        let now = see(&open.sides.now, Side::New);
        cx.spawn(async move |pages, cx| {
            let seen = Sides {
                before: before.await,
                now: now.await,
            };
            let answer = answer(seen);
            let _ = pages.update(cx, |pages, cx| pages.tell(id, &answer, cx));
        })
        .detach();
    }

    /// The user has the question now.
    fn refuse_for_agent(&self, id: i64, looking: Looking, cx: &mut Context<Self>) {
        match &self.used {
            Some(UsedPages::Open(open)) if !open.has_ended(cx) => {
                let wish = Wish {
                    looking,
                    only_changes: true,
                };
                self.see_for_agent(id, open, wish, PageAnswer::NeedsYesToUse, cx);
            }
            _ => self.look_for_agent(id, looking, cx),
        }
    }

    fn open_for_agent(
        &mut self,
        id: i64,
        wanted: WantedPages,
        looking: Looking,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(app) = &self.app else {
            return self.tell(id, &PageAnswer::NoSetup, cx);
        };
        let first = app.pages.first().cloned().unwrap_or_default();
        self.show_to_user(window, cx);
        if let Some(UsedPages::Opening { .. }) = &self.used {
            // Asking for it again would start all over.
            self.leave_setup(cx);
            self.agents.waiting_for_pages.push((id, looking));
            let earlier = self.agents.wanted.take().unwrap_or_default();
            self.agents.wanted = Some(wanted.or(earlier));
            return cx.notify();
        }
        if let Some(UsedPages::Open(open)) = &self.used
            && !open.has_ended(cx)
        {
            self.leave_setup(cx);
            if let Some(page) = &wanted.page {
                self.go_to_in_both(page, cx);
            }
            if !self.show_as_wanted(&wanted, cx) {
                return self.refuse_for_agent(id, looking, cx);
            }
            return self.look_for_agent(id, looking, cx);
        }
        self.agents.waiting_for_pages.push((id, looking));
        let mut wanted = wanted;
        let page = wanted.page.take().unwrap_or(first);
        self.agents.wanted = Some(wanted);
        self.use_page(page, window, cx);
    }

    /// After the pages opened, or didn't.
    pub(super) fn tell_opened(&mut self, cx: &mut Context<Self>) {
        let is_open = matches!(self.used, Some(UsedPages::Open(_)));
        let mut may_all = true;
        if let Some(wanted) = self.agents.wanted.take_if(|_| is_open) {
            if let Some(page) = &wanted.page {
                self.go_to_in_both(page, cx);
            }
            may_all = self.show_as_wanted(&wanted, cx);
        }
        let needs_yes = matches!(self.shown, Shown::Question(_));
        for (id, looking) in std::mem::take(&mut self.agents.waiting_for_pages) {
            match &self.used {
                Some(_) if !may_all => self.refuse_for_agent(id, looking, cx),
                Some(_) => self.look_for_agent(id, looking, cx),
                None if needs_yes => self.tell(id, &PageAnswer::NeedsYes, cx),
                None => self.tell(id, &PageAnswer::Stopped, cx),
            }
        }
    }

    /// The user went away from the pages.
    pub(in crate::web_pages) fn tell_stopped(&mut self, cx: &App) {
        self.agents.wanted = None;
        for (id, _) in std::mem::take(&mut self.agents.waiting_for_pages) {
            self.tell(id, &PageAnswer::Stopped, cx);
        }
    }

    /// False when the user has to say yes to a part of it first.
    fn show_as_wanted(&mut self, wanted: &WantedPages, cx: &mut Context<Self>) -> bool {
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
        // What the user clicks would count in a deployed version then, without them knowing.
        let wants_same = wanted.does_same == Some(true);
        if wants_same && !self.may_agent_use(&[Side::Old, Side::New], cx) {
            cx.notify();
            return false;
        }
        if let (Some(does_same), Some(UsedPages::Open(open))) = (wanted.does_same, &mut self.used) {
            open.does_same = does_same;
            open.share_mouse(cx);
        }
        cx.notify();
        true
    }

    fn act_for_agent(
        &mut self,
        id: i64,
        versions: Versions,
        action: Action,
        looking: Looking,
        cx: &mut Context<Self>,
    ) {
        let wanted: &[Side] = match versions {
            Versions::Both => &[Side::Old, Side::New],
            Versions::Before => &[Side::Old],
            Versions::Now => &[Side::New],
        };
        // Nothing is done in the other version either, so they stay the same.
        if !action.only_looks() && !self.may_agent_use(wanted, cx) {
            return self.refuse_for_agent(id, looking, cx);
        }
        let open = match &self.used {
            Some(UsedPages::Open(open)) if !open.has_ended(cx) => open,
            _ => return self.look_for_agent(id, looking, cx),
        };
        let pages = open.all().filter(|(side, _)| wanted.contains(side));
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
                Some(UsedPages::Open(open)) => {
                    let answer = move |seen| {
                        if problems.is_empty() {
                            PageAnswer::Open(seen)
                        } else {
                            PageAnswer::NotDone(problems, seen)
                        }
                    };
                    let wish = Wish {
                        looking,
                        only_changes: true,
                    };
                    pages.see_for_agent(id, open, wish, answer, cx);
                }
                // The user closed them in the meantime.
                _ => pages.look_for_agent(id, looking, cx),
            });
        })
        .detach();
    }

    fn take_picture_for_agent(
        &self,
        id: i64,
        wanted: WantedPicture,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let WantedPicture {
            versions,
            is_whole,
            of,
        } = wanted;
        let part = match of {
            Some(name) => ShotPart::Named(name),
            None if is_whole => ShotPart::Whole,
            None => ShotPart::Visible,
        };
        let Some(taking) = self.save_picture_of(part, versions, window, cx) else {
            return self.look_for_agent(id, Looking::default(), cx);
        };
        cx.spawn(async move |pages, cx| {
            let answer = match taking.await {
                Ok(picture) => PageAnswer::Picture(versions, picture),
                Err(reason) => PageAnswer::Failed(reason, no_steps()),
            };
            let _ = pages.update(cx, |pages, cx| pages.tell(id, &answer, cx));
        })
        .detach();
    }

    /// The list asks the user first when that is needed.
    fn test_for_agent(&mut self, id: i64, folder: String, window: &Window, cx: &mut Context<Self>) {
        let mut apps = self.apps.iter().flatten();
        let Some(app) = apps.find(|app| app.folder == folder) else {
            return self.tell(id, &PageAnswer::NoSetup, cx);
        };
        let repository = app.repository.clone();
        self.show_to_user(window, cx);
        self.agents.waiting_for_test.push(id);
        if self.setting_up.is_none() {
            self.set_up(repository, cx);
        }
        if let Some(list) = &self.setting_up {
            list.update(cx, |list, cx| list.test_when_read(folder, cx));
        }
    }

    pub(in crate::web_pages) fn tell_tested(
        &mut self,
        list: &Entity<WebAppList>,
        cx: &mut Context<Self>,
    ) {
        for id in std::mem::take(&mut self.agents.waiting_for_test) {
            match list.read(cx).last_test() {
                Some((following, ended)) => self.tell_test(id, following, ended, cx),
                None => self.tell(id, &PageAnswer::Stopped, cx),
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
            Some(TestEnd::NeedsYes) => self.tell(id, &PageAnswer::NeedsYes, cx),
            Some(TestEnd::Works(problem)) => self.tell(id, &PageAnswer::Tested(problem), cx),
            Some(TestEnd::Failed(reason)) => self.tell_steps_of(id, following, Some(reason), cx),
            None => self.tell_steps_of(id, following, None, cx),
        }
    }
}

/// How the test of a setup ended.
pub(in crate::web_pages) enum TestEnd {
    NeedsYes,
    Works(Option<PageProblem>),
    Failed(String),
}
