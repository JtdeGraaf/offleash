//! A list to choose from, a question of a page, and that nobody answers. A browser shows them outside of the page, so
//! Offleash shows its own.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::{
    Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, anchored, deferred, div, point, px, rems,
};
use offleash_core::web_apps::elements::{Choice, Choices, Target};
use rust_i18n::t;

use crate::web_pages::live_page::{Did, News, ShownPage};

const HIGHEST_LIST_REMS: f32 = 20.;

/// A list to choose from.
pub(super) struct OpenList {
    /// How to find it again.
    target: Target,
    choices: Choices,
    scroll: ScrollHandle,
}

impl OpenList {
    pub(super) fn new(target: Target, choices: Choices) -> Self {
        let list = Self {
            target,
            choices,
            scroll: ScrollHandle::new(),
        };
        list.show_chosen();
        list
    }

    fn step(&mut self, is_down: bool) {
        self.choices.chosen = next_choice(&self.choices.options, self.choices.chosen, is_down);
        self.show_chosen();
    }

    fn show_chosen(&self) {
        // Nothing can be chosen yet.
        if let Ok(chosen) = usize::try_from(self.choices.chosen) {
            self.scroll.scroll_to_item(chosen);
        }
    }

    fn chosen(&self) -> Option<&Choice> {
        let chosen = usize::try_from(self.choices.chosen).ok()?;
        self.choices.options.get(chosen)
    }
}

/// The nearest one that can be chosen. Stays at the last one.
fn next_choice(options: &[Choice], chosen: i64, is_down: bool) -> i64 {
    let mut can_be_chosen = (0..)
        .zip(options)
        .filter(|(_, option)| option.can_be_chosen)
        .map(|(number, _)| number);
    let next = if is_down {
        can_be_chosen.find(|number| *number > chosen)
    } else {
        can_be_chosen.take_while(|number| *number < chosen).last()
    };
    next.unwrap_or(chosen)
}

impl ShownPage {
    fn choose(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(OpenList { target, .. }) = self.choosing.take() {
            self.do_next(move |page| {
                let is_chosen = page.choose(&target, &text);
                is_chosen.then_some(News::Did(Did::Choose(target, text)))
            });
            cx.notify();
        }
    }

    /// Nothing happens when the page asks nothing.
    pub(super) fn answer(&mut self, is_yes: bool, cx: &mut Context<Self>) {
        if self.question.take().is_some() {
            drop(self.answerer.run(move |page| page.answer(is_yes)));
            cx.notify();
        }
    }

    /// Also for the other version.
    fn answer_as_user(&mut self, is_yes: bool, cx: &mut Context<Self>) {
        self.answer(is_yes, cx);
        cx.emit(Did::Answer(is_yes));
    }

    /// True when a question is open.
    pub(super) fn press_key_in_question(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        if self.question.is_none() {
            return false;
        }
        match name {
            "enter" => self.answer_as_user(true, cx),
            "escape" => self.answer_as_user(false, cx),
            _ => {}
        }
        true
    }

    /// True when a list is open.
    pub(super) fn press_key_in_list(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let Some(list) = &mut self.choosing else {
            return false;
        };
        match name {
            "up" => list.step(false),
            "down" => list.step(true),
            "enter" | "space" => match list.chosen().map(|choice| choice.text.clone()) {
                Some(text) => self.choose(text, cx),
                None => self.choosing = None,
            },
            "escape" | "tab" => self.choosing = None,
            _ => {}
        }
        cx.notify();
        true
    }

    /// Below the field, on top of everything.
    pub(super) fn show_choices(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let list = self.choosing.as_ref()?;
        let choices = &list.choices;
        let scale = self.scale();
        let inside = point(px(choices.spot.x / scale), px(choices.spot.y / scale));
        let rows = choices.options.iter().zip(0..).map(|(choice, number)| {
            let text = choice.text.clone();
            let row = Button::new(("choice", number as usize)).ghost().small();
            row.label(text.clone())
                .justify_start()
                .disabled(!choice.can_be_chosen)
                .selected(number == choices.chosen)
                .on_click(cx.listener(move |shown, _, _, cx| shown.choose(text.clone(), cx)))
        });
        let list = div()
            .id("choices")
            .track_scroll(&list.scroll)
            .occlude()
            .flex()
            .flex_col()
            .max_h(rems(HIGHEST_LIST_REMS))
            .overflow_y_scroll()
            .p_1()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .on_mouse_down_out(cx.listener(|shown, _, _, cx| {
                shown.choosing = None;
                cx.notify();
            }))
            .children(rows);
        let place = anchored().position(self.bounds.origin + inside);
        Some(deferred(place.snap_to_window().child(list)))
    }

    /// Instead of the page of the browser itself, which offers things that don't work here.
    pub(super) fn show_no_answer(&self, cx: &Context<Self>) -> Option<Div> {
        let reason = self.no_answer.as_ref()?;
        let text = t!("pages.address_without_answer", address = self.address);
        let reason = div()
            .text_color(cx.theme().muted_foreground)
            .child(reason.clone());
        let again = Button::new("ask address again").outline().small();
        let again = again
            .label(t!("pages.ask_again").to_string())
            .on_click(cx.listener(|shown, _, _, cx| shown.follow(Did::Reload, cx)));
        let around = div().absolute().inset_0().occlude().p_4();
        let around = around.bg(cx.theme().background).flex().flex_col().gap_2();
        let text = div().whitespace_normal().child(text.to_string());
        Some(
            around
                .child(text)
                .child(reason)
                .child(div().flex().child(again)),
        )
    }

    pub(super) fn show_question(&self, cx: &Context<Self>) -> Option<Div> {
        let question = self.question.as_ref()?;
        let answer = |id: &'static str, text: String, is_yes: bool| {
            let answer = Button::new(id).small().label(text);
            answer.on_click(cx.listener(move |shown, _, _, cx| shown.answer_as_user(is_yes, cx)))
        };
        let no = question.can_say_no;
        let no = no.then(|| answer("answer no", t!("pages.cancel").to_string(), false).outline());
        let yes = answer("answer yes", t!("pages.ok").to_string(), true).primary();
        let box_ = div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .child(div().whitespace_normal().child(question.text.clone()))
            .child(div().flex().justify_end().gap_2().children(no).child(yes));
        let around = div().absolute().inset_0().occlude().flex();
        Some(around.items_center().justify_center().child(box_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrow_keys_skip_what_cannot_be_chosen() {
        let options = [false, true, false, true].map(|can_be_chosen| Choice {
            text: String::new(),
            can_be_chosen,
        });

        assert_eq!(next_choice(&options, -1, true), 1);
        assert_eq!(next_choice(&options, 1, true), 3);
        assert_eq!(next_choice(&options, 3, true), 3);
        assert_eq!(next_choice(&options, 3, false), 1);
        assert_eq!(next_choice(&options, 1, false), 1);
    }
}
