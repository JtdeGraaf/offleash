//! The bar above the pages that the user uses.

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, IconName, Selectable as _, Sizable as _};
use gpui_kit::{Context, Div, IntoElement, ParentElement as _, Styled as _, assets, div, rems};
use offleash_core::comments::Side;
use offleash_core::settings::PageWidth;
use rust_i18n::t;

use crate::web_pages::WebPages;
use crate::web_pages::live_page::{Did, PickFor};
use crate::web_pages::using::picture::show_way_to_picture;
use crate::web_pages::using::{OpenPages, UsedPages};

const ADDRESS_WIDTH_REMS: f32 = 16.;

impl WebPages {
    pub(super) fn show_way_back(cx: &Context<Self>) -> Button {
        Button::new("close pages")
            .ghost()
            .small()
            .icon(IconName::ChevronLeft)
            .label(t!("pages.close").to_string())
            .on_click(cx.listener(|pages, _, _, cx| pages.stop_using(cx)))
    }

    pub(super) fn fill_bar(&self, bar: Div, open: &OpenPages, cx: &Context<Self>) -> Div {
        let has_both = open.all().count() > 1;
        let same = has_both.then(|| {
            Checkbox::new("do the same")
                .label(t!("pages.same").to_string())
                .checked(open.does_same && open.only.is_none())
                .disabled(open.only.is_some())
                .on_click(cx.listener(|pages, is_on: &bool, _, cx| {
                    if let Some(UsedPages::Open(open)) = &mut pages.used {
                        open.does_same = *is_on;
                        open.share_mouse(cx);
                        cx.notify();
                    }
                }))
        });
        let sides = has_both.then(|| show_sides(open.only, cx));
        bar.flex_wrap()
            .child(self.show_address(open, cx))
            .children(sides)
            .child(self.show_widths(open.width.as_ref(), cx))
            .children(same)
            .children(self.show_way_to_new_code(open, cx))
            .child(show_way_to_comment(open, cx))
            .child(show_way_to_picture(open, cx))
            .child(show_way_to_browser(cx))
    }

    /// Null while the pages have the code of the review.
    fn show_way_to_new_code(&self, open: &OpenPages, cx: &Context<Self>) -> Option<Button> {
        let is_updating = open.updating.is_some();
        let text = if is_updating {
            t!("pages.loading_new_code")
        } else {
            t!("pages.load_new_code")
        };
        let button = Button::new("load new code").primary().small();
        let button = button
            .label(text.to_string())
            .disabled(is_updating)
            .on_click(cx.listener(|pages, _, _, cx| pages.load_new_code(cx)));
        (is_updating || open.code != self.code).then_some(button)
    }

    /// Where the marked version is, and how to go somewhere else.
    fn show_address(&self, open: &OpenPages, cx: &Context<Self>) -> Div {
        let marked = open.marked_page();
        let can_go_back = marked.is_some_and(|page| page.read(cx).can_go_back);
        let work = |button: Button, did: Did| {
            let page = marked.cloned();
            button.ghost().small().on_click(move |_, _, cx| {
                if let Some(page) = &page {
                    page.update(cx, |page, cx| page.do_as_user(did.clone(), cx));
                }
            })
        };
        let back = Button::new("page back").icon(IconName::ArrowLeft);
        let back = back
            .tooltip(t!("pages.back").to_string())
            .accessibility_label(t!("pages.back").to_string())
            .disabled(!can_go_back);
        let reload = Button::new("reload page").icon(assets::IconName::RotateCw);
        let reload = reload
            .tooltip(t!("pages.reload").to_string())
            .accessibility_label(t!("pages.reload").to_string());
        let field = Input::new(&open.address).small();
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(work(back, Did::GoBack))
            .child(work(reload, Did::Reload))
            .child(div().w(rems(ADDRESS_WIDTH_REMS)).child(field))
            .child(self.show_known_pages(cx))
    }

    /// Those in the settings.
    fn show_known_pages(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let pages = self.app.iter().flat_map(|app| app.pages.clone());
        let (known, pages) = (pages.collect::<Vec<_>>(), cx.weak_entity());
        let button = Button::new("known pages").ghost().small();
        let button = button
            .icon(IconName::ChevronDown)
            .accessibility_label(t!("pages.known").to_string());
        button.dropdown_menu(move |menu, _, _| {
            known.iter().fold(menu, |menu, page| {
                let (pages, chosen) = (pages.clone(), page.clone());
                let item = PopupMenuItem::new(page.clone());
                menu.item(item.on_click(move |_, window, cx| {
                    // The review can be closed by now.
                    let _ = pages.update(cx, |pages, cx| pages.go_to_page(&chosen, window, cx));
                }))
            })
        })
    }

    fn show_widths(&self, chosen: Option<&PageWidth>, cx: &Context<Self>) -> impl IntoElement {
        let widths = self.programs.read(cx).settings.web.live_widths.iter();
        let widths = widths.map(|width| {
            let text = format!("{} · {}", width.name, width.width);
            (text, Some(width.clone()))
        });
        let fit = (t!("pages.fit").to_string(), None);
        let widths: Vec<_> = [fit].into_iter().chain(widths).collect();
        let shown = widths.iter().find(|(_, width)| width.as_ref() == chosen);
        let shown = shown.map(|(text, _)| text.clone());
        // An agent can ask for any width.
        let shown = shown.or_else(|| chosen.map(|width| width.width.to_string()));
        let shown = shown.unwrap_or_default();
        let (chosen, pages) = (chosen.cloned(), cx.weak_entity());
        let button = Button::new("page width").outline().xsmall().label(shown);
        let choose = button
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                widths.iter().fold(menu, |menu, (text, width)| {
                    let (pages, is_chosen) = (pages.clone(), *width == chosen);
                    let width = width.clone();
                    let item = PopupMenuItem::new(text.clone()).checked(is_chosen);
                    menu.item(item.on_click(move |_, _, cx| {
                        let width = width.clone();
                        // The review can be closed by now.
                        let _ = pages.update(cx, |pages, cx| pages.choose_width(width, cx));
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

fn show_way_to_comment(open: &OpenPages, cx: &Context<WebPages>) -> Button {
    let picks = open.picks(cx) == Some(PickFor::Comment);
    let next = (!picks).then_some(PickFor::Comment);
    let text = if picks {
        t!("preview.pick")
    } else {
        t!("preview.comment")
    };
    Button::new("comment on page")
        .ghost()
        .small()
        .icon(assets::IconName::MessageSquareText)
        .label(text.to_string())
        .selected(picks)
        .on_click(cx.listener(move |pages, _, window, cx| pages.pick(next, window, cx)))
}

fn show_way_to_browser(cx: &Context<WebPages>) -> Button {
    let text = t!("pages.in_browser").to_string();
    Button::new("open in browser")
        .ghost()
        .small()
        .icon(assets::IconName::ExternalLink)
        .tooltip(text.clone())
        .accessibility_label(text)
        .on_click(cx.listener(|pages, _, _, cx| pages.open_in_browser(cx)))
}

/// Before, both or now.
fn show_sides(only: Option<Side>, cx: &Context<WebPages>) -> ButtonGroup {
    let choices = [
        ("only before", t!("preview.before"), Some(Side::Old)),
        ("both", t!("pages.both"), None),
        ("only now", t!("preview.now"), Some(Side::New)),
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
        .on_click(cx.listener(move |pages, clicked: &Vec<usize>, _, cx| {
            if let Some(choice) = clicked.first() {
                pages.show_only(to_choose[*choice], cx);
            }
        }))
}
