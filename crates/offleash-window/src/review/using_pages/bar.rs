//! The bar above the pages that the user uses.

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, IconName, Selectable as _, Sizable as _};
use gpui_kit::{Context, Div, IntoElement, ParentElement as _, Styled as _, assets, div};
use offleash_core::settings::PageWidth;
use rust_i18n::t;

use crate::review::live_page::Did;
use crate::review::loaded::LoadedReview;
use crate::review::using_pages::{OpenPages, Side, UsedPages};

impl LoadedReview {
    pub(super) fn show_way_back(cx: &Context<Self>) -> Button {
        Button::new("close pages")
            .ghost()
            .small()
            .icon(IconName::ChevronLeft)
            .label(t!("pages.close").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.stop_using_pages(cx)))
    }

    pub(super) fn fill_bar(&self, bar: Div, open: &OpenPages, cx: &Context<Self>) -> Div {
        let has_both = open.all().count() > 1;
        let same = has_both.then(|| {
            Checkbox::new("do the same")
                .label(t!("pages.same").to_string())
                .checked(open.does_same && open.only.is_none())
                .disabled(open.only.is_some())
                .on_click(cx.listener(|review, is_on: &bool, _, cx| {
                    if let Some(UsedPages::Open(open)) = &mut review.pages.used {
                        open.does_same = *is_on;
                        cx.notify();
                    }
                }))
        });
        let sides = has_both.then(|| show_sides(open.only, cx));
        bar.flex_wrap()
            .child(Self::show_moves(open, cx))
            .children(sides)
            .child(self.show_widths(open.width.as_ref(), cx))
            .children(same)
    }

    /// In every version on screen.
    fn show_moves(open: &OpenPages, cx: &Context<Self>) -> Div {
        let work = |button: Button, did: Did| {
            let pages: Vec<_> = open.shown().map(|(_, page)| page.clone()).collect();
            button.ghost().small().on_click(move |_, _, cx| {
                for page in &pages {
                    page.update(cx, |page, cx| page.follow(did.clone(), cx));
                }
            })
        };
        let back = Button::new("page back").icon(IconName::ArrowLeft);
        let back = back
            .tooltip(t!("pages.back").to_string())
            .accessibility_label(t!("pages.back").to_string())
            .disabled(!open.shown().any(|(_, page)| page.read(cx).can_go_back));
        let reload = Button::new("reload page").icon(assets::IconName::RotateCw);
        let reload = reload
            .tooltip(t!("pages.reload").to_string())
            .accessibility_label(t!("pages.reload").to_string());
        let ways = div().flex().items_center().gap_1();
        ways.child(work(back, Did::GoBack))
            .child(work(reload, Did::Reload))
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
}

/// Before, both or now.
fn show_sides(only: Option<Side>, cx: &Context<LoadedReview>) -> ButtonGroup {
    let choices = [
        ("only before", t!("preview.before"), Some(Side::Before)),
        ("both", t!("pages.both"), None),
        ("only now", t!("preview.now"), Some(Side::Now)),
    ];
    let to_choose = choices.each_ref().map(|(_, _, choice)| *choice);
    let buttons = choices.map(|(id, text, choice)| {
        let button = Button::new(id).label(text.to_string());
        button.selected(choice == only)
    });
    ButtonGroup::new("sides")
        .outline()
        .xsmall()
        .children(buttons)
        .on_click(cx.listener(move |review, clicked: &Vec<usize>, _, cx| {
            if let Some(choice) = clicked.first() {
                review.show_only(to_choose[*choice], cx);
            }
        }))
}
