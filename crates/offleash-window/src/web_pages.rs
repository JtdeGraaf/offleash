//! The pages of a web app, before and now. The user looks at pictures of them, or uses the pages themselves.

mod asked_app;
mod live_page;
mod pictures;
mod using;

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::Path;
use std::rc::Rc;

use gpui_kit::{App, Context, Entity, EventEmitter, Global, IntoElement, Render, Window};
use offleash_core::changes::Changes;
use offleash_core::comments::PagePlace;
use offleash_core::look::Source;
use offleash_core::settings::WebApp;
use offleash_core::web_apps::{OtherBrowser, UsedBy, WebApps, find_web_app};

use crate::background::{BackgroundStore, run_in_background};
use crate::other_programs::{OtherPrograms, OtherProgramsEvent};
use crate::web_pages::pictures::{PageWork, Shown};
use crate::web_pages::using::{ShowNewCode, UsedPages};

pub use crate::web_pages::live_page::bind_keys;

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
    /// Null when the user set up no app for this repository, or until that is known.
    app: Option<WebApp>,
    running: Rc<BackgroundStore<WebApps>>,
    /// Null when the first browser works.
    other_browser: Option<OtherBrowser>,
    /// How the apps know these pages.
    used_by: UsedBy,
    /// Is another one when the code is.
    code: u64,
    busy_with: Option<PageWork>,
    shown: Shown,
    /// Null while the user only looks.
    used: Option<UsedPages>,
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
            drop(pages.stop());
        })
        .detach();
        cx.on_app_quit(|pages, _| pages.stop()).detach();
        let running = SharedWebApps::find(&source.data_folder, cx);
        let pages = Self {
            source,
            programs,
            app: None,
            running,
            other_browser: None,
            used_by: UsedBy(cx.entity_id().as_u64()),
            code: mark_of(changes),
            busy_with: None,
            shown: Shown::Nothing,
            used: None,
            on_comment: Box::new(on_comment),
        };
        pages.find_app(cx);
        pages
    }

    fn find_app(&self, cx: &mut Context<Self>) {
        let root = self.source.root.clone();
        let settings = self.programs.read(cx).settings.web.clone();
        let finding = run_in_background(cx, move || find_web_app(&root, &settings));
        cx.spawn(async move |pages, cx| {
            // Git tells about its problems elsewhere in the review.
            let Ok(Some(app)) = finding.await else {
                return;
            };
            let _ = pages.update(cx, |pages, cx| {
                pages.app = Some(app);
                cx.notify();
            });
        })
        .detach();
    }

    fn stop(&self) -> impl Future<Output = ()> + use<> {
        let used_by = self.used_by;
        self.running.run(move |apps| apps.stop(used_by))
    }

    /// Without one there is nothing to show.
    pub fn has_app(&self) -> bool {
        self.app.is_some()
    }

    /// They need all the room then.
    pub fn is_used(&self) -> bool {
        self.used.is_some()
    }

    /// Whether the file changes how a page looks.
    pub fn has_code(&self, path: &str, cx: &App) -> bool {
        let settings = &self.programs.read(cx).settings.web;
        let app = self.app.as_ref();
        app.is_some_and(|app| app.has_page_code(path, settings))
    }

    /// Pictures of earlier code are then marked as old.
    pub fn follow_code(&mut self, changes: &Changes, cx: &mut Context<Self>) {
        let code = mark_of(changes);
        if code != self.code {
            self.code = code;
            self.bring_new_code(ShowNewCode::WhenAsked, cx);
        }
        cx.notify();
    }

    /// Back to the pictures.
    pub fn stop_using(&mut self, cx: &mut Context<Self>) {
        self.used = None;
        cx.notify();
    }
}

fn mark_of(changes: &Changes) -> u64 {
    let mut mark = DefaultHasher::new();
    for change in changes.files() {
        change.patch.hash(&mut mark);
    }
    mark.finish()
}

impl Render for WebPages {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.used {
            Some(used) => self.show_used(used, cx).into_any_element(),
            None => self.show_pictures(cx).into_any_element(),
        }
    }
}
