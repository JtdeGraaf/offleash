//! Lets the user use a page of a web app, before and now, instead of looking at its picture.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _};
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
    /// The only one that is shown, so it is larger.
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
        if open.does_same {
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

    fn show_widths(&self, chosen: Option<&PageWidth>, cx: &Context<Self>) -> impl IntoElement {
        let widths = self.live.settings.rendering.web.live_widths.iter();
        let widths = widths.map(|width| {
            let text = format!("{} · {}", width.name, width.width);
            (text, Some(width.clone()))
        });
        let fit = (t!("pages.fit").to_string(), None);
        let widths: Vec<_> = [fit].into_iter().chain(widths).collect();
        let shown = widths.iter().find(|(_, width)| width.as_ref() == chosen);
        let shown = shown.map_or_else(String::new, |(text, _)| text.clone());
        let (chosen, review) = (chosen.cloned(), cx.weak_entity());
        let button = Button::new("page width").outline().xsmall().label(shown);
        let choose = button
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                widths.iter().fold(menu, |menu, (text, width)| {
                    let (review, is_chosen) = (review.clone(), *width == chosen);
                    let width = width.clone();
                    let item = PopupMenuItem::new(text.clone()).checked(is_chosen);
                    menu.item(item.on_click(move |_, _, cx| {
                        let width = width.clone();
                        // The review can be closed by now.
                        let _ = review.update(cx, |review, cx| review.choose_width(width, cx));
                    }))
                })
            });
        let title = t!("pages.width").to_string();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(title)
            .child(choose)
    }

    fn stop_using_pages(&mut self, cx: &mut Context<Self>) {
        self.pages.used = None;
        cx.notify();
    }

    /// Takes the whole place of the start page. Null while the user uses no page.
    pub(super) fn show_used_pages(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let used = self.pages.used.as_ref()?;
        let close = show_action("close pages", t!("pages.close").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.stop_using_pages(cx)));
        let bar = div().flex().items_center().gap_4().child(close);
        let shown = match used {
            UsedPages::Opening => bar.child(t!("pages.opening").to_string()),
            UsedPages::Problem(reason) => bar.child(
                div()
                    .text_color(cx.theme().danger)
                    .whitespace_normal()
                    .child(reason.clone()),
            ),
            UsedPages::Open(open) => {
                let back = show_action("page back", t!("pages.back").to_string());
                let back = back.disabled(!open.all().any(|(_, page)| page.read(cx).can_go_back));
                let back = back.on_click(cx.listener(|review, _, _, cx| {
                    if let Some(UsedPages::Open(open)) = &review.pages.used {
                        let pages: Vec<_> = open.all().map(|(_, page)| page.clone()).collect();
                        for page in pages {
                            page.update(cx, |page, cx| page.follow(Did::GoBack, cx));
                        }
                    }
                }));
                let has_both = open.all().count() > 1;
                let same = has_both.then(|| {
                    Checkbox::new("do the same")
                        .label(t!("pages.same").to_string())
                        .checked(open.does_same)
                        .on_click(cx.listener(|review, is_on: &bool, _, cx| {
                            if let Some(UsedPages::Open(open)) = &mut review.pages.used {
                                open.does_same = *is_on;
                                cx.notify();
                            }
                        }))
                });
                let shown = open.all();
                let shown = shown.filter(|(side, _)| open.only.is_none_or(|only| only == *side));
                let sides = shown.map(|(side, page)| show_used_side(side, page, open, cx));
                let sides = div().flex().flex_1().min_h_0().gap_4().children(sides);
                let widths = self.show_widths(open.width.as_ref(), cx);
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .gap_3()
                    .child(bar.child(back).child(widths).children(same))
                    .child(sides)
            }
        };
        let around = div().id("used pages").size_full();
        Some(around.text_sm().p_4().child(shown).into_any_element())
    }
}

fn show_used_side(
    side: Side,
    page: &Entity<ShownPage>,
    open: &OpenPages,
    cx: &Context<LoadedReview>,
) -> Div {
    let (id, title) = match side {
        Side::Before => ("only before", t!("preview.before")),
        Side::Now => ("only now", t!("preview.now")),
    };
    let (text, next) = match open.only {
        Some(_) => (t!("pages.both"), None),
        None => (t!("pages.only_this"), Some(side)),
    };
    let choose =
        show_action(id, text.to_string()).on_click(cx.listener(move |review, _, _, cx| {
            if let Some(UsedPages::Open(open)) = &mut review.pages.used {
                open.only = next;
                cx.notify();
            }
        }));
    let quiet = cx.theme().muted_foreground;
    let title = div().flex_none().text_color(quiet).child(title.to_string());
    let shown = page.read(cx);
    let lost = shown.is_lost.then(|| {
        let text = t!("pages.not_here").to_string();
        div().flex_none().text_color(cx.theme().warning).child(text)
    });
    let address = shown.address.clone();
    let address = div().flex_1().min_w_0().truncate().child(address);
    let heading = div().flex().items_center().gap_2();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            heading
                .child(title)
                .child(address)
                .children(lost)
                .child(choose),
        )
        .child(div().flex_1().min_h_0().child(page.clone()))
}

fn show_action(id: &'static str, text: String) -> Button {
    Button::new(id).link().xsmall().label(text)
}
