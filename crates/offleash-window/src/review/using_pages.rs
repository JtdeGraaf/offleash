//! Lets the user use a page of a web app, before and now, instead of looking at its picture.

mod bar;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Window, div,
};
use offleash_core::rendering::RenderingError;
use offleash_core::rendering::web::live::PageSize;
use offleash_core::rendering::web::{AskedPage, LiveAnswer, Sides};
use offleash_core::settings::PageWidth;
use rust_i18n::t;

use crate::error_text::ErrorText as _;
use crate::review::live_page::{Did, ShownPage, listen};
use crate::review::loaded::LoadedReview;
use crate::review::pages::Shown;

pub(super) enum UsedPages {
    Opening,
    Open(OpenPages),
    Problem(SharedString),
}

pub(super) struct OpenPages {
    /// Null for a version that has no such app.
    sides: Sides<Option<Entity<ShownPage>>>,
    /// The only one that is shown.
    only: Option<Side>,
    /// What the user does in one is also done in the other.
    does_same: bool,
    /// Null when a page is as wide as there is room for.
    width: Option<PageWidth>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Before,
    Now,
}

impl OpenPages {
    fn all(&self) -> impl Iterator<Item = (Side, &Entity<ShownPage>)> {
        let before = self.sides.before.iter().map(|page| (Side::Before, page));
        before.chain(self.sides.now.iter().map(|page| (Side::Now, page)))
    }

    fn shown(&self) -> impl Iterator<Item = (Side, &Entity<ShownPage>)> {
        let is_shown = |side| self.only.is_none_or(|only| only == side);
        self.all().filter(move |(side, _)| is_shown(*side))
    }
}

impl LoadedReview {
    pub(super) fn use_page(&mut self, page: String, window: &Window, cx: &mut Context<Self>) {
        let Some(app) = self.pages.app.clone() else {
            return;
        };
        self.pages.used = Some(UsedPages::Opening);
        let (source, allowed) = (self.live.source.clone(), self.rendered.allowed);
        let settings = self.live.settings.rendering.clone();
        let size = PageSize {
            width: settings.web.width as f32,
            height: settings.web.height as f32,
        };
        let asked = AskedPage {
            page,
            sharpness: window.scale_factor(),
        };
        let (before, news_before) = listen(cx.svg_renderer());
        let (now, news_now) = listen(cx.svg_renderer());
        let opening = self.pages.running.run(move |apps| {
            let listeners = Sides { before, now };
            let code = source.compared();
            apps.open_live(code, &app, &settings, allowed, &asked, listeners)
        });
        cx.spawn(async move |review, cx| {
            let answer: Result<LiveAnswer, RenderingError> = opening.await;
            let _ = review.update(cx, |review, cx| {
                // The user can have closed it again.
                if !matches!(review.pages.used, Some(UsedPages::Opening)) {
                    return;
                }
                review.pages.used = match answer {
                    Ok(LiveAnswer::Opened(sides)) => {
                        let mut show = |page: Option<_>, news| {
                            page.map(|page| cx.new(|cx| ShownPage::new(page, news, size, cx)))
                        };
                        let sides = Sides {
                            before: show(sides.before, news_before),
                            now: show(sides.now, news_now),
                        };
                        for page in sides.before.iter().chain(&sides.now) {
                            cx.observe(page, |_, _, cx| cx.notify()).detach();
                            cx.subscribe(page, Self::do_the_same).detach();
                        }
                        Some(UsedPages::Open(OpenPages {
                            sides,
                            only: None,
                            does_same: false,
                            width: None,
                        }))
                    }
                    Ok(LiveAnswer::NeedsTrust(trust)) => {
                        review.pages.forget(cx);
                        review.pages.shown = Shown::Question(trust);
                        None
                    }
                    Err(error) => Some(UsedPages::Problem(error.text().into())),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn do_the_same(&mut self, from: Entity<ShownPage>, did: &Did, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &self.pages.used else {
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

    fn choose_width(&mut self, width: Option<PageWidth>, cx: &mut Context<Self>) {
        if let Some(UsedPages::Open(open)) = &mut self.pages.used {
            for (_, page) in open.all() {
                let width = width.as_ref().map(|width| width.width);
                page.update(cx, |page, cx| page.set_width(width, cx));
            }
            open.width = width;
            cx.notify();
        }
    }

    fn show_only(&mut self, only: Option<Side>, cx: &mut Context<Self>) {
        if let Some(UsedPages::Open(open)) = &mut self.pages.used {
            open.only = only;
            cx.notify();
        }
    }

    fn stop_using_pages(&mut self, cx: &mut Context<Self>) {
        self.pages.used = None;
        cx.notify();
    }

    /// Takes the whole place of the start page. Null while the user uses no page.
    pub(super) fn show_used_pages(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let used = self.pages.used.as_ref()?;
        let bar = div().flex().flex_none().items_center().gap_4();
        let bar = bar.child(Self::show_way_back(cx));
        let shown = match used {
            UsedPages::Opening => bar.child(t!("pages.opening").to_string()),
            UsedPages::Problem(reason) => bar.child(
                div()
                    .text_color(cx.theme().danger)
                    .whitespace_normal()
                    .child(reason.clone()),
            ),
            UsedPages::Open(open) => {
                let sides = open.shown();
                let sides = sides.map(|(side, page)| self.show_used_side(side, page, cx));
                let sides = div().flex().flex_1().min_h_0().gap_4().children(sides);
                let page = div().flex().flex_col().size_full().gap_3();
                page.child(self.fill_bar(bar, open, cx)).child(sides)
            }
        };
        let around = div().id("used pages").size_full();
        Some(around.text_sm().p_4().child(shown).into_any_element())
    }

    fn show_used_side(&self, side: Side, page: &Entity<ShownPage>, cx: &Context<Self>) -> Div {
        let title = match side {
            Side::Before => t!("preview.before"),
            Side::Now => t!("preview.now"),
        };
        let shown = page.read(cx);
        let quiet = cx.theme().muted_foreground;
        let app = self.pages.app.as_ref();
        let address = app.map(|app| app.page_at(&shown.address).to_owned());
        let address = address.map(|address| {
            let address = div().min_w_0().truncate().child(address);
            address.text_color(quiet)
        });
        let lost = shown.is_lost.then(|| {
            let text = t!("pages.not_here").to_string();
            div().flex_none().text_color(cx.theme().warning).child(text)
        });
        let heading = div().flex().flex_none().items_center().gap_2();
        let title = div().flex_none().child(title.to_string());
        let side = div().flex().flex_col().flex_1().min_w_0().gap_1();
        side.child(heading.child(title).children(address).children(lost))
            .child(div().flex_1().min_h_0().child(page.clone()))
    }
}
