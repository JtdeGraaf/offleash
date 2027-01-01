//! The pages of a web app, before and now. The user looks at pictures of them, or uses the pages themselves.

mod app_list;
mod asked_app;
mod deployed;
mod live_page;
mod pictures;
mod using;

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window,
    div,
};
use offleash_core::changes::Changes;
use offleash_core::comments::PagePlace;
use offleash_core::look::Source;
use offleash_core::page_requests::WhyClosed;
use offleash_core::running::progress::{Sides, Working};
use offleash_core::settings::{SettingsFile, WebApp};
use offleash_core::web_apps::{
    OtherBrowser, UsedBy, WebApps, find_web_apps, first_to_look_at, repository_of,
};

use crate::background::{BackgroundStore, run_in_background};
use crate::following::Following;
use crate::other_programs::{OtherPrograms, OtherProgramsEvent};
use crate::web_pages::app_list::{SavedApps, TestEnded};
use crate::web_pages::pictures::{PageWork, Shown};
use crate::web_pages::using::UsedPages;
use crate::web_pages::using::agents::AgentRequests;

pub use crate::web_pages::app_list::{Left, ListedApps, WebAppList};
pub use crate::web_pages::live_page::bind_keys;
pub use crate::web_pages::using::agents::AgentShows;

/// All reviews share them, because two of them can't use the same copy at the same time.
struct SharedWebApps(Rc<BackgroundStore<WebApps>>);

impl Global for SharedWebApps {}

impl SharedWebApps {
    fn find(data_folder: &Path, cx: &mut App) -> Rc<BackgroundStore<WebApps>> {
        if !cx.has_global::<Self>() {
            let apps = WebApps::new(data_folder.to_path_buf());
            let shared = Rc::new(BackgroundStore::new(apps, cx));
            cx.set_global(Self(shared));
        }
        cx.global::<Self>().0.clone()
    }
}

pub struct WebPages {
    source: Source,
    programs: Entity<OtherPrograms>,
    /// Those that the user set up for this repository. Null until that is known.
    apps: Option<Vec<WebApp>>,
    /// The one to look at. Null when there is none.
    app: Option<WebApp>,
    /// Where the user wants to see the exact version, instead of the one that is deployed.
    runs_code: Sides<bool>,
    /// What changed in the review.
    paths: Vec<String>,
    /// To set up the app, or to change that.
    setting_up: Option<Entity<WebAppList>>,
    /// It comes back as the user left it, with how the tests ended.
    left_setup: Option<Entity<WebAppList>>,
    running: Rc<BackgroundStore<WebApps>>,
    /// Null when the first browser works.
    other_browser: Option<OtherBrowser>,
    /// How the apps know these pages.
    used_by: UsedBy,
    /// Is another one when the code is.
    code: u64,
    busy_with: Option<PageWork>,
    /// Everything that can still be busy, to stop it when the review closes.
    works: Vec<Working>,
    /// How far the app is. It stays after something went wrong.
    following: Option<Entity<Following>>,
    /// Opens as soon as the window can.
    wants_page: Option<String>,
    /// The page that opens after the user says yes. Null for the pictures.
    wanted_after_yes: Option<String>,
    shown: Shown,
    /// Null while the user only looks.
    used: Option<UsedPages>,
    agents: AgentRequests,
    on_comment: Box<OnComment>,
}

/// The user wants to write about this place.
type OnComment = dyn Fn(PagePlace, &mut Window, &mut App);

/// The browser of the user did not open, and why.
pub struct NotOpened(pub String);

impl EventEmitter<NotOpened> for WebPages {}

impl WebPages {
    pub fn new(
        source: Source,
        changes: &Changes,
        programs: Entity<OtherPrograms>,
        on_comment: impl Fn(PagePlace, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.subscribe(&programs, |pages, _, event, cx| {
            if matches!(event, OtherProgramsEvent::Allowed) {
                pages.go_on_after_yes(cx);
            }
        })
        .detach();
        // The servers would go on after the review.
        cx.on_release(|pages, cx| {
            pages.forget_pictures(cx);
            pages.set_used(None, cx);
            drop(pages.stop());
        })
        .detach();
        cx.on_app_quit(|pages, _| pages.stop()).detach();
        cx.default_global::<SavedApps>();
        cx.observe_global::<SavedApps>(Self::find_apps).detach();
        let running = SharedWebApps::find(&source.data_folder, cx);
        let mut pages = Self {
            source,
            programs,
            apps: None,
            app: None,
            runs_code: Sides::default(),
            paths: paths_of(changes),
            setting_up: None,
            left_setup: None,
            running,
            other_browser: None,
            used_by: UsedBy::Review(cx.entity_id().as_u64()),
            code: mark_of(changes),
            busy_with: None,
            works: Vec::new(),
            following: None,
            wants_page: None,
            wanted_after_yes: None,
            shown: Shown::Nothing,
            used: None,
            agents: AgentRequests::default(),
            on_comment: Box::new(on_comment),
        };
        pages.listen_to_agents(cx);
        pages.find_apps(cx);
        pages
    }

    /// The settings can have changed since the review opened.
    fn find_apps(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        let finding = run_in_background(cx, move || {
            let file = SettingsFile::in_folder(&source.data_folder);
            // A mistake in them is told elsewhere.
            let web = file.read().ok()?.rendering.web;
            // Git tells about its problems elsewhere in the review.
            let apps = find_web_apps(&source.root, &web).ok()?;
            Some((apps, repository_of(&source.root).ok()?))
        });
        cx.spawn(async move |pages, cx| {
            let Some((apps, repository)) = finding.await else {
                return;
            };
            let _ = pages.update(cx, |pages, cx| pages.take_over_apps(apps, repository, cx));
        })
        .detach();
    }

    fn take_over_apps(&mut self, apps: Vec<WebApp>, repository: PathBuf, cx: &mut Context<Self>) {
        let chosen = self.app.as_ref();
        let chosen = chosen.and_then(|app| apps.iter().find(|one| one.folder == app.folder));
        let paths: Vec<&str> = self.paths.iter().map(String::as_str).collect();
        let chosen = chosen.cloned().or_else(|| first_to_look_at(&apps, &paths));
        self.take_over_setup(chosen.as_ref());
        self.app = chosen;
        if apps.is_empty() && self.setting_up.is_none() {
            self.set_up(repository, cx);
        }
        self.apps = Some(apps);
        cx.notify();
    }

    /// Pages that are open belong to the setup from before, so they open again.
    fn take_over_setup(&mut self, app: Option<&WebApp>) {
        let (Some(last), Some(app), Some(UsedPages::Open(open))) = (&self.app, app, &self.used)
        else {
            return;
        };
        // Otherwise the user is still at work in the setup.
        if self.setting_up.is_none() && !app.is_same_except_pages(last) {
            self.wants_page = Some(open.page().to_owned());
        }
    }

    fn leave_setup(&mut self, cx: &mut App) {
        if let Some(list) = self.setting_up.take() {
            list.update(cx, |list, cx| list.leave(cx));
            self.left_setup = Some(list);
        }
    }

    fn set_up(&mut self, repository: PathBuf, cx: &mut Context<Self>) {
        if let Some(list) = self.left_setup.take() {
            list.update(cx, |list, cx| list.read_again(cx));
            self.setting_up = Some(list);
            return cx.notify();
        }
        let listed = ListedApps::Of {
            repository,
            programs: self.programs.clone(),
            root: self.source.root.clone(),
        };
        let data_folder = self.source.data_folder.clone();
        let list = cx.new(|cx| WebAppList::new(&data_folder, listed, cx));
        cx.subscribe(&list, |pages, _, _: &Left, cx| {
            pages.leave_setup(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&list, |pages, list, _: &TestEnded, cx| {
            pages.tell_tested(&list, cx)
        })
        .detach();
        self.setting_up = Some(list);
        cx.notify();
    }

    fn stop(&self) -> impl Future<Output = ()> + use<> {
        self.works.iter().for_each(Working::cancel);
        let used_by = self.used_by;
        self.running.run(move |apps| apps.stop(used_by))
    }

    /// Also without a setup, because the user can make one then.
    pub fn is_useful(&self, cx: &App) -> bool {
        self.app.is_some() || self.paths.iter().any(|path| self.has_code(path, cx))
    }

    pub fn has_app(&self) -> bool {
        self.app.is_some()
    }

    /// Whether the file changes how a page looks.
    pub fn has_code(&self, path: &str, cx: &App) -> bool {
        let settings = &self.programs.read(cx).settings.web;
        match self.apps.as_deref() {
            // Not a moment too early, or it would tell to set up an app that is there.
            None => false,
            Some([]) => settings.page_code.is_match(path),
            Some(apps) => apps.iter().any(|app| app.has_page_code(path, settings)),
        }
    }

    /// Pictures of earlier code are then marked as old.
    pub fn follow_code(&mut self, changes: &Changes, cx: &mut Context<Self>) {
        let code = mark_of(changes);
        if code != self.code {
            self.code = code;
            self.paths = paths_of(changes);
            self.bring_new_code(cx);
        }
        cx.notify();
    }

    fn set_used(&mut self, used: Option<UsedPages>, cx: &mut App) {
        if let Some(UsedPages::Open(open)) = &mut self.used {
            open.forget_picture(cx);
        }
        self.used = used;
    }

    /// Back to the pictures.
    pub fn stop_using(&mut self, cx: &mut Context<Self>) {
        if let Some(UsedPages::Opening { working, .. }) = &self.used {
            working.cancel();
        }
        if self.used.is_some() {
            self.agents.why_closed = Some(WhyClosed::ByUser);
        }
        self.set_used(None, cx);
        self.following = None;
        self.tell_stopped(cx);
        cx.notify();
    }
}

fn paths_of(changes: &Changes) -> Vec<String> {
    let files = changes.files().iter();
    files.map(|change| change.path.clone()).collect()
}

fn mark_of(changes: &Changes) -> u64 {
    let mut mark = DefaultHasher::new();
    for change in changes.files() {
        change.patch.hash(&mut mark);
    }
    mark.finish()
}

impl Render for WebPages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(page) = self.wants_page.take() {
            cx.defer_in(window, move |pages, window, cx| {
                pages.use_page(page, window, cx);
            });
        }
        if let (Some(used), None) = (&self.used, &self.setting_up) {
            return self.show_used(used, cx).into_any_element();
        }
        div()
            .id("pages")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .child(self.show_page_list(cx))
            .into_any_element()
    }
}
