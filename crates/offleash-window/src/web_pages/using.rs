//! Lets the user use a page of a web app, before and now, instead of looking at its picture.

pub(super) mod agents;
mod bar;
mod picture;

use std::mem::take;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, Focusable as _, InteractiveElement as _,
    ParentElement as _, SharedString, Stateful, Styled as _, Task, Window, div, relative,
};
use offleash_core::comments::{PagePlace, Side};
use offleash_core::running::RunningError;
use offleash_core::running::progress::{Sides, Step, Working};
use offleash_core::settings::{PageWidth, WebApp};
use offleash_core::trust::Trust;
use offleash_core::web_apps::deployed::DeployedCommit;
use offleash_core::web_apps::live::PageSize;
use offleash_core::web_apps::shots::ShotPart;
use offleash_core::web_apps::{AskedPage, LiveAnswer};
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::web_pages::deployed::title_of;
use crate::web_pages::live_page::{
    Did, Loaded, NewCodeWanted, PickFor, Picked, ShownPage, Used, listen,
};
use crate::web_pages::pictures::Shown;
use crate::web_pages::using::picture::TakenPicture;
use crate::web_pages::{NotOpened, WebPages};

pub(super) enum UsedPages {
    /// Stops when the reader asks for another page.
    Opening {
        working: Working,
        _task: Task<()>,
    },
    Open(Box<OpenPages>),
    Problem(SharedString),
}

pub(super) struct OpenPages {
    /// As these run.
    pub(super) app: WebApp,
    /// What a deployed version runs. Null until it is known, and for one that Offleash started.
    pub(super) commits: Sides<Option<DeployedCommit>>,
    /// Null for a version that has no such app.
    sides: Sides<Option<Entity<ShownPage>>>,
    /// The only one that is shown.
    only: Option<Side>,
    /// The one that the bar is about: where the user clicked last.
    marked: Side,
    /// To type where to go.
    address: Entity<InputState>,
    /// What the field above was filled with last. The user can have typed something else since.
    filled_in: SharedString,
    /// What the user does in one is also done in the other.
    pub(super) does_same: bool,
    /// Null when a page is as wide as there is room for.
    width: Option<PageWidth>,
    /// Which code the pages have. Another one than that of the review after an edit.
    code: u64,
    /// Null unless the user looks at a picture for others.
    picture: Option<Box<TakenPicture>>,
    /// Null unless the pages are getting the code as it is now.
    updating: Option<Task<()>>,
    /// The user wants to see the new code. Until then loading a page again would throw away what they typed in it.
    wants_reload: bool,
}

impl OpenPages {
    fn all(&self) -> impl Iterator<Item = (Side, &Entity<ShownPage>)> {
        let before = self.sides.before.iter().map(|page| (Side::Old, page));
        before.chain(self.sides.now.iter().map(|page| (Side::New, page)))
    }

    fn shown(&self) -> impl Iterator<Item = (Side, &Entity<ShownPage>)> {
        let is_shown = |side| self.only.is_none_or(|only| only == side);
        self.all().filter(move |(side, _)| is_shown(*side))
    }

    pub(super) fn side_of(&self, page: &Entity<ShownPage>) -> Option<Side> {
        let mut all = self.all();
        all.find(|(_, one)| *one == page).map(|(side, _)| side)
    }

    pub(super) fn shows_both(&self) -> bool {
        self.only.is_none()
    }

    pub(super) fn commit_of(&self, side: Side) -> Option<&DeployedCommit> {
        match side {
            Side::Old => self.commits.before.as_ref(),
            Side::New => self.commits.now.as_ref(),
        }
    }

    /// Where the marked version is, such as `/cart`.
    pub(super) fn page(&self) -> &str {
        &self.filled_in
    }

    /// Null when no version has this app.
    fn marked_page(&self) -> Option<&Entity<ShownPage>> {
        let mut all = self.all();
        all.find(|(side, _)| *side == self.marked)
            .map(|(_, page)| page)
    }

    /// A page without its browser can only be opened again.
    fn has_ended(&self, cx: &App) -> bool {
        self.all().any(|(_, page)| page.read(cx).has_ended)
    }

    fn picks(&self, cx: &Context<WebPages>) -> Option<PickFor> {
        self.all().find_map(|(_, page)| page.read(cx).picks)
    }

    /// Only what the user can see does the same, or it would be a surprise.
    fn share_mouse(&self, cx: &mut Context<WebPages>) {
        let is_shared = self.does_same && self.only.is_none();
        for (_, page) in self.all() {
            page.update(cx, |page, cx| {
                page.is_shared = is_shared;
                page.hide_pointer(cx);
            });
        }
    }

    fn mark(&mut self, side: Side, cx: &mut Context<WebPages>) {
        self.marked = side;
        let has_both = self.all().count() > 1;
        for (one, page) in self.all() {
            let is_marked = has_both && one == side;
            page.update(cx, |page, cx| {
                page.is_marked = is_marked;
                // The bar shows where this page is.
                cx.notify();
            });
        }
    }
}

impl WebPages {
    pub(super) fn use_page(&mut self, page: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(app) = self.ask_app(cx) else {
            return;
        };
        // It would lie over the page.
        self.leave_setup(cx);
        self.agents.wants_to_use.clear();
        // One that still opens isn't wanted any more.
        if let Some(UsedPages::Opening { working, .. }) = &self.used {
            working.cancel();
        }
        self.follow(&app, &[Step::Opening], cx);
        let working = app.working.clone();
        let (code, wanted) = (self.code, page.clone());
        let asked = AskedPage {
            page,
            sharpness: window.scale_factor(),
        };
        let (before, news_before) = listen(cx.svg_renderer());
        let (now, news_now) = listen(cx.svg_renderer());
        let opening = self.running.run(move |apps| {
            let listeners = Sides { before, now };
            let app = app.read_settings_again();
            let answer = apps.open_live(app.review(), &asked, listeners);
            (answer, app, apps.browser_used_instead())
        });
        let task = cx.spawn_in(window, async move |pages, cx| {
            let (answer, app, other_browser) = opening.await;
            let _ = pages.update_in(cx, |pages, window, cx| {
                // The user can have closed it again.
                if !matches!(pages.used, Some(UsedPages::Opening { .. })) {
                    return;
                }
                let web = &app.settings.web;
                let size = PageSize {
                    width: web.width as f32,
                    height: web.height as f32,
                };
                let running = app.app.clone();
                pages.remember_app(app, other_browser, cx);
                let has_failed = answer
                    .as_ref()
                    .is_err_and(|error| !matches!(error, RunningError::Cancelled));
                pages.stop_following(has_failed, cx);
                let used = match answer {
                    Ok(LiveAnswer::Opened(sides)) => {
                        let mut show = |page: Option<_>, news| {
                            page.map(|page| cx.new(|cx| ShownPage::new(page, news, size, cx)))
                        };
                        let sides = Sides {
                            before: show(sides.before, news_before),
                            now: show(sides.now, news_now),
                        };
                        Some(UsedPages::Open(Box::new(Self::connect_pages(
                            running, sides, code, window, cx,
                        ))))
                    }
                    Ok(LiveAnswer::NeedsTrust(trust)) => {
                        pages.ask_before(wanted, trust, cx);
                        None
                    }
                    Err(RunningError::Cancelled) => None,
                    Err(error) => Some(UsedPages::Problem(error.text().into())),
                };
                pages.set_used(used, cx);
                pages.tell_opened(cx);
                cx.notify();
            });
        });
        let opening = UsedPages::Opening {
            working,
            _task: task,
        };
        self.set_used(Some(opening), cx);
        cx.notify();
    }

    /// The page opens after a yes.
    fn ask_before(&mut self, page: String, trust: Trust, cx: &mut Context<Self>) {
        self.forget_pictures(cx);
        self.shown = Shown::Question(trust);
        self.wanted_after_yes = Some(page);
    }

    fn connect_pages(
        app: WebApp,
        sides: Sides<Option<Entity<ShownPage>>>,
        code: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> OpenPages {
        for page in sides.before.iter().chain(&sides.now) {
            cx.observe_in(page, window, |pages, _, window, cx| {
                pages.fill_in_address(window, cx);
                cx.notify();
            })
            .detach();
            cx.subscribe(page, Self::do_the_same).detach();
            cx.subscribe(page, |pages, _, _: &NewCodeWanted, cx| {
                pages.load_new_code(cx)
            })
            .detach();
            cx.subscribe(page, |pages, page, _: &Loaded, cx| {
                pages.look_up_commit(&page, cx)
            })
            .detach();
            cx.subscribe_in(page, window, Self::take_over_picked)
                .detach();
            cx.subscribe(page, |pages, used, _: &Used, cx| {
                if let Some(UsedPages::Open(open)) = &mut pages.used
                    && let Some(side) = open.side_of(&used)
                {
                    open.mark(side, cx);
                }
            })
            .detach();
        }
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("pages.address").to_string()));
        cx.subscribe_in(&address, window, |pages, address, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let page = address.read(cx).value().to_string();
                pages.go_to_page(&page, window, cx);
            }
        })
        .detach();
        let marked = if sides.now.is_some() {
            Side::New
        } else {
            Side::Old
        };
        let mut open = OpenPages {
            app,
            commits: Sides::default(),
            sides,
            only: None,
            marked,
            address,
            filled_in: SharedString::default(),
            does_same: false,
            width: None,
            code,
            picture: None,
            updating: None,
            wants_reload: false,
        };
        open.mark(marked, cx);
        open
    }

    /// Shows where the marked version is, after it went somewhere.
    fn fill_in_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &mut self.used else {
            return;
        };
        let Some(page) = open.marked_page() else {
            return;
        };
        let page = open.app.page_at(open.marked, &page.read(cx).address);
        let page = SharedString::from(page);
        if page != open.filled_in {
            open.filled_in = page.clone();
            let field = open.address.clone();
            field.update(cx, |field, cx| field.set_value(page, window, cx));
        }
    }

    /// Where a comment was made. A page that is there already stays as the user left it.
    pub fn show_place(&mut self, place: &PagePlace, window: &mut Window, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &mut self.used else {
            return self.use_page(place.page.clone(), window, cx);
        };
        if open.only.is_some_and(|only| only != place.side) {
            open.only = Some(place.side);
        }
        open.mark(place.side, cx);
        self.fill_in_address(window, cx);
        let is_there =
            matches!(&self.used, Some(UsedPages::Open(open)) if open.filled_in == place.page);
        if !is_there {
            self.go_to_page(&place.page, window, cx);
        }
    }

    /// In both versions, to compare them.
    fn go_to_page(&mut self, page: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_in_both(page, cx);
        if let Some(UsedPages::Open(open)) = &self.used
            && let Some(shown) = open.marked_page()
        {
            shown.focus_handle(cx).focus(window, cx);
        }
    }

    /// The keys stay where the user uses them.
    fn go_to_in_both(&mut self, page: &str, cx: &Context<Self>) {
        let Some(UsedPages::Open(open)) = &mut self.used else {
            return;
        };
        // So the field shows where the page is, also when that is where it was.
        open.filled_in = SharedString::default();
        for (side, shown) in open.all() {
            shown.read(cx).go_to(open.app.address_of(side, page));
        }
    }

    /// Loads the pages again with the code as it is now. The one from before the changes only when it is on screen.
    pub(super) fn load_new_code(&mut self, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &mut self.used else {
            return;
        };
        if open.has_ended(cx) {
            self.wants_page = Some(open.page().to_owned());
            return cx.notify();
        }
        open.wants_reload = true;
        self.bring_new_code(cx);
    }

    /// Many apps show it by themselves then, and what the user typed stays.
    pub(super) fn bring_new_code(&mut self, cx: &mut Context<Self>) {
        let app = self.ask_app(cx);
        let (Some(UsedPages::Open(open)), Some(app)) = (&mut self.used, app) else {
            return;
        };
        let code = self.code;
        let wants_reload = open.wants_reload;
        let updating = self
            .running
            .run(move |apps| apps.update_live(app.review(), wants_reload));
        open.updating = Some(cx.spawn(async move |pages, cx| {
            let updated = updating.await;
            let _ = pages.update(cx, |pages, cx| pages.show_new_code(updated, code, cx));
        }));
        cx.notify();
    }

    fn show_new_code(
        &mut self,
        updated: Result<Option<Trust>, RunningError>,
        code: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(UsedPages::Open(open)) = &mut self.used else {
            return;
        };
        open.updating = None;
        cx.notify();
        if let Ok(Some(trust)) = updated {
            // Such as after a commit of someone else.
            let page = open.page().to_owned();
            self.set_used(None, cx);
            return self.ask_before(page, trust, cx);
        }
        if !take(&mut open.wants_reload) {
            return;
        }
        if let Err(error) = updated {
            return self.set_used(Some(UsedPages::Problem(error.text().into())), cx);
        }
        open.code = code;
        for (_, page) in open.shown() {
            page.update(cx, |page, cx| page.follow(Did::Reload, cx));
        }
    }

    fn do_the_same(&mut self, from: Entity<ShownPage>, did: &Did, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &self.used else {
            return;
        };
        // What the user can't see would be a surprise.
        if open.does_same && open.only.is_none() {
            let others = open.all().filter(|(_, page)| **page != from);
            let others: Vec<_> = others.map(|(_, page)| page.clone()).collect();
            for page in others {
                page.update(cx, |page, cx| page.follow(did.clone(), cx));
            }
        }
    }

    /// The next click on a page is to choose something in it.
    fn pick(&mut self, picks: Option<PickFor>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &self.used else {
            return;
        };
        for (_, page) in open.all() {
            page.update(cx, |page, cx| page.pick(picks, cx));
        }
        // So Escape stops it.
        if let Some(page) = open.marked_page() {
            page.focus_handle(cx).focus(window, cx);
        }
    }

    fn take_over_picked(
        &mut self,
        page: &Entity<ShownPage>,
        picked: &Picked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pick(None, window, cx);
        let element = match picked {
            Picked::Nothing => return,
            Picked::Picture(target) => {
                let part = ShotPart::Element(target.clone());
                return self.take_picture_of(part, window, cx);
            }
            Picked::Comment(element) => element,
        };
        let Some(UsedPages::Open(open)) = &self.used else {
            return;
        };
        let Some(side) = open.side_of(page) else {
            return;
        };
        let shown = page.read(cx);
        let place = PagePlace {
            page: open.app.page_at(side, &shown.address).to_owned(),
            side,
            width: shown.page_width(),
            element: element.clone(),
        };
        (self.on_comment)(place, window, cx);
    }

    fn choose_width(&mut self, width: Option<PageWidth>, cx: &mut Context<Self>) {
        if let Some(UsedPages::Open(open)) = &mut self.used {
            for (_, page) in open.all() {
                let width = width.as_ref().map(|width| width.width);
                page.update(cx, |page, cx| page.set_width(width, cx));
            }
            open.width = width;
            cx.notify();
        }
    }

    fn show_only(&mut self, only: Option<Side>, cx: &mut Context<Self>) {
        if let Some(UsedPages::Open(open)) = &mut self.used {
            open.only = only;
            open.share_mouse(cx);
            open.mark(only.unwrap_or(open.marked), cx);
        }
    }

    /// The page of the marked version, in the browser of the user.
    fn open_in_browser(&self, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &self.used else {
            return;
        };
        let Some(page) = open.marked_page() else {
            return;
        };
        let (app, side) = (open.app.clone(), open.marked);
        let page = app.page_at(side, &page.read(cx).address).to_owned();
        let settings = &self.programs.read(cx).settings;
        let (settings, limits) = (settings.web.clone(), settings.limits());
        let (running, used_by) = (&self.running, self.used_by);
        let opening = running
            .run(move |apps| apps.open_window(&app, used_by, &settings, limits, side, &page));
        cx.spawn(async move |pages, cx| {
            if let Err(error) = opening.await {
                let _ = pages.update(cx, |_, cx| cx.emit(NotOpened(error.text())));
            }
        })
        .detach();
    }

    pub(super) fn show_used(&self, used: &UsedPages, cx: &Context<Self>) -> Stateful<Div> {
        let bar = div().flex().flex_none().items_center().gap_4();
        let bar = bar.child(Self::show_way_back(cx));
        let shown = match used {
            UsedPages::Opening { .. } => {
                let all = div().flex().flex_col().gap_3();
                let bar = bar.child(t!("pages.opening").to_string());
                all.child(bar).children(self.following.clone())
            }
            UsedPages::Problem(reason) => {
                let reason = div().whitespace_normal().child(reason.clone());
                let all = div().flex().flex_col().gap_3().child(bar);
                all.child(reason.text_color(cx.theme().danger))
                    .children(self.following.clone())
            }
            UsedPages::Open(open) => {
                if let Some(taken) = &open.picture {
                    return Self::show_around(self.show_picture(taken, cx));
                }
                let sides = open.shown();
                let sides = sides.map(|(side, page)| self.show_used_side(open, side, page, cx));
                let sides = div().flex().flex_1().min_h_0().gap_4().children(sides);
                let page = div().flex().flex_col().size_full().gap_3();
                page.child(self.fill_bar(bar, open, cx))
                    .children(self.warn_about_same(open, cx))
                    .children(self.ask_for_agent(cx))
                    .children(self.tell_other_browser(cx))
                    .child(sides)
            }
        };
        Self::show_around(shown)
    }

    fn show_around(shown: Div) -> Stateful<Div> {
        let around = div().id("used pages").size_full();
        around.text_sm().p_4().child(shown)
    }

    fn show_used_side(
        &self,
        open: &OpenPages,
        side: Side,
        page: &Entity<ShownPage>,
        cx: &Context<Self>,
    ) -> Div {
        let shown = page.read(cx);
        let address = match open.app.deployed_at(side) {
            Some(_) => shown.address.to_string(),
            None => open.app.page_at(side, &shown.address).to_owned(),
        };
        let address = div().min_w_0().truncate().child(address);
        let address = address.text_color(cx.theme().muted_foreground);
        let lost = shown.is_lost.then(|| {
            let text = t!("pages.not_here").to_string();
            div().flex_none().text_color(cx.theme().warning).child(text)
        });
        let heading = div().flex().flex_none().items_center().gap_2();
        let title = div().flex_shrink_0().max_w(relative(0.6)).truncate();
        let title = title.child(title_of(&open.app, side));
        let state = self.show_deployed_state(open, side, cx);
        let side = div().flex().flex_col().flex_1().min_w_0().gap_1();
        side.child(heading.child(title).child(address).children(lost))
            .children(state)
            .child(div().flex_1().min_h_0().child(page.clone()))
    }
}
