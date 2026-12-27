//! A list to choose from, and a question of a page. A browser shows them outside of the page, so Offleash shows its own.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::{
    Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, anchored, deferred, div, point, px, rems,
};
use rust_i18n::t;

use crate::review::live_page::{Did, News, ShownPage};

const HIGHEST_LIST_REMS: f32 = 20.;

impl ShownPage {
    fn choose(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some((target, _)) = self.choosing.take() {
            self.do_next(move |page| {
                let is_chosen = page.choose(&target, &text);
                is_chosen.then_some(News::Did(Did::Choose(target, text)))
            });
            cx.notify();
        }
    }

    fn answer(&mut self, is_yes: bool, cx: &mut Context<Self>) {
        self.question = None;
        drop(self.answerer.run(move |page| page.answer(is_yes)));
        cx.notify();
    }

    /// Below the field, on top of everything.
    pub(super) fn show_choices(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let (_, choices) = self.choosing.as_ref()?;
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

    pub(super) fn show_question(&self, cx: &Context<Self>) -> Option<Div> {
        let question = self.question.as_ref()?;
        let answer = |id: &'static str, text: String, is_yes: bool| {
            let answer = Button::new(id).small().label(text);
            answer.on_click(cx.listener(move |shown, _, _, cx| shown.answer(is_yes, cx)))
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
