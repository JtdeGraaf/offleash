//! What an agent wants to remember. The user accepts or declines it, or says what has to be better.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, EventEmitter, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div,
};
use offleash_core::notes::{Proposal, Tried};
use rust_i18n::t;

use crate::notes::tried::show_tried;

pub(super) enum ProposalEvent {
    Accepted {
        is_for_all: bool,
    },
    Declined,
    /// With what has to be better.
    BetterAsked(String),
    /// The user wants to change it by hand.
    EditAsked,
    FeedbackClosed,
}

impl EventEmitter<ProposalEvent> for ProposalCard {}

pub(super) struct ProposalCard {
    pub(super) proposal: Proposal,
    /// Null until it was tried.
    tried: Option<Result<Tried, SharedString>>,
    is_for_all: bool,
    /// Whether an agent can make it better.
    has_agent: bool,
    /// The agent still has to do something with the feedback.
    is_waiting: bool,
    feedback: Option<Feedback>,
}

struct Feedback {
    input: Entity<InputState>,
    /// Only once it is on screen. Before that, the window takes the focus back.
    wants_focus: bool,
    _events: Subscription,
}

impl ProposalCard {
    pub(super) fn new(proposal: Proposal, has_agent: bool) -> Self {
        Self {
            proposal,
            tried: None,
            is_for_all: false,
            has_agent,
            is_waiting: false,
            feedback: None,
        }
    }

    /// A better one. The user's choices and feedback stay.
    pub(super) fn replace(&mut self, proposal: Proposal, cx: &mut Context<Self>) {
        self.proposal = proposal;
        self.tried = None;
        cx.notify();
    }

    pub(super) fn show_result(
        &mut self,
        tried: Result<Tried, SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.tried = Some(tried);
        cx.notify();
    }

    pub(super) fn set_waiting(&mut self, is_waiting: bool, cx: &mut Context<Self>) {
        if self.is_waiting != is_waiting {
            self.is_waiting = is_waiting;
            cx.notify();
        }
    }

    pub(super) fn is_typing(&self, window: &Window, cx: &App) -> bool {
        let feedback = self.feedback.as_ref();
        feedback.is_some_and(|feedback| {
            let focus = feedback.input.focus_handle(cx);
            focus.contains_focused(window, cx)
        })
    }

    fn start_feedback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("notes.feedback_example").to_string())
        });
        let events = cx.subscribe(&input, |card, _, event, cx| {
            if let InputEvent::PressEnter { .. } = event {
                card.send_feedback(cx);
            }
        });
        self.feedback = Some(Feedback {
            input,
            wants_focus: true,
            _events: events,
        });
        cx.notify();
    }

    fn send_feedback(&mut self, cx: &mut Context<Self>) {
        let Some(feedback) = &self.feedback else {
            return;
        };
        let text = feedback.input.read(cx).value().trim().to_owned();
        if !text.is_empty() {
            cx.emit(ProposalEvent::BetterAsked(text));
            self.close_feedback(cx);
        }
    }

    fn close_feedback(&mut self, cx: &mut Context<Self>) {
        self.feedback = None;
        cx.emit(ProposalEvent::FeedbackClosed);
        cx.notify();
    }

    fn show_choices(&self, cx: &Context<Self>) -> Div {
        let accept = Button::new("accept note")
            .primary()
            .small()
            .label(t!("notes.accept").to_string())
            .on_click(cx.listener(|card, _, _, cx| {
                let is_for_all = card.is_for_all;
                cx.emit(ProposalEvent::Accepted { is_for_all });
            }));
        let improve = self.has_agent.then(|| {
            Button::new("improve note")
                .outline()
                .small()
                .label(t!("notes.improve").to_string())
                .tooltip(t!("notes.improve_hint").to_string())
                .on_click(cx.listener(|card, _, window, cx| card.start_feedback(window, cx)))
        });
        let edit = Button::new("edit proposal")
            .ghost()
            .small()
            .label(t!("notes.change_proposal").to_string())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProposalEvent::EditAsked)));
        let decline = Button::new("decline note")
            .ghost()
            .small()
            .label(t!("notes.cancel").to_string())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProposalEvent::Declined)));
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(accept)
            .children(improve)
            .child(decline)
            .child(div().flex_1())
            .child(edit)
    }

    fn show_feedback(&self, feedback: &Feedback, cx: &Context<Self>) -> Div {
        let input = Input::new(&feedback.input)
            .id("note feedback")
            .small()
            .aria_label(t!("notes.feedback_example").to_string());
        let send = Button::new("send feedback")
            .primary()
            .small()
            .label(t!("notes.send_feedback").to_string())
            .on_click(cx.listener(|card, _, _, cx| card.send_feedback(cx)));
        let cancel = Button::new("cancel feedback")
            .ghost()
            .small()
            .label(t!("notes.stop_changing").to_string())
            .on_click(cx.listener(|card, _, _, cx| card.close_feedback(cx)));
        div()
            .flex()
            .items_center()
            .gap_2()
            .on_key_down(cx.listener(|card, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    card.close_feedback(cx);
                }
            }))
            .child(div().flex_1().min_w_0().child(input))
            .child(send)
            .child(cancel)
    }
}

impl Render for ProposalCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(feedback) = &mut self.feedback
            && std::mem::take(&mut feedback.wants_focus)
        {
            let input = feedback.input.clone();
            cx.defer_in(window, move |_, window, cx| {
                input.focus_handle(cx).focus(window, cx);
            });
        }
        let theme = cx.theme();
        let quiet = theme.muted_foreground;
        let Proposal { text, pattern, .. } = &self.proposal;
        let files = if pattern.files.is_empty() {
            t!("notes.all_files").to_string()
        } else {
            pattern.files.clone()
        };
        let code = div()
            .font_family(theme.mono_font_family.clone())
            .child(pattern.code.clone());
        let looks_for = div()
            .flex()
            .flex_wrap()
            .gap_x_3()
            .child(
                div()
                    .text_color(quiet)
                    .child(t!("notes.looks_for").to_string()),
            )
            .child(code)
            .child(div().text_color(quiet).child(files));
        let is_for_all = Checkbox::new("proposal for all repositories")
            .small()
            .label(t!("notes.for_all").to_string())
            .checked(self.is_for_all)
            .on_change(cx.listener(|card, is_for_all: &bool, _, cx| {
                card.is_for_all = *is_for_all;
                cx.notify();
            }));
        let waiting = self.is_waiting.then(|| {
            div()
                .text_color(quiet)
                .child(t!("notes.better_asked").to_string())
        });
        let choices = match &self.feedback {
            Some(feedback) => self.show_feedback(feedback, cx),
            None => self.show_choices(cx),
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap_2()
            .whitespace_normal()
            .child(
                div()
                    .text_color(quiet)
                    .child(t!("notes.proposal").to_string()),
            )
            .child(text.clone())
            .child(looks_for)
            .children(self.tried.as_ref().map(|tried| show_tried(tried, cx)))
            .child(is_for_all)
            .children(waiting)
            .child(choices)
    }
}
