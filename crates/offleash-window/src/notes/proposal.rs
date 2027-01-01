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
use offleash_core::comments::Comment;
use offleash_core::notes::{Proposal, Tried, WrittenPattern};
use offleash_core::sessions::SessionStatus;
use rust_i18n::t;

use crate::comments::show_comment_status;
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

/// What an agent still has to do with the feedback of the user.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Asked {
    Nothing,
    Sending,
    /// With the request, and what the session that gets it does.
    Waiting(Box<Comment>, Option<SessionStatus>),
}

pub(super) struct ProposalCard {
    pub(super) proposal: Proposal,
    /// Null until it was tried.
    tried: Option<Result<Tried, SharedString>>,
    is_for_all: bool,
    asked: Asked,
    /// What the user wanted to be better the last time.
    wish: Option<String>,
    /// Why an agent did not make it better. Empty when it did not say so.
    answer: Option<String>,
    /// It came after feedback of the user.
    is_better: bool,
    shows_pattern: bool,
    feedback: Option<Feedback>,
}

struct Feedback {
    input: Entity<InputState>,
    /// Only once it is on screen. Before that, the window takes the focus back.
    wants_focus: bool,
    _events: Subscription,
}

impl ProposalCard {
    pub(super) fn new(proposal: Proposal) -> Self {
        Self {
            proposal,
            tried: None,
            is_for_all: false,
            asked: Asked::Nothing,
            wish: None,
            answer: None,
            is_better: false,
            shows_pattern: false,
            feedback: None,
        }
    }

    /// A better one. The user's choices and feedback stay.
    pub(super) fn replace(&mut self, proposal: Proposal, cx: &mut Context<Self>) {
        self.proposal = proposal;
        self.tried = None;
        self.asked = Asked::Nothing;
        self.wish = None;
        self.answer = None;
        self.is_better = true;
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

    /// An answer stays until the user asks again, also when it is null from then on.
    pub(super) fn show_asked(
        &mut self,
        asked: Asked,
        answer: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let answer = answer.or_else(|| self.answer.clone());
        if self.asked != asked || self.answer != answer {
            (self.asked, self.answer) = (asked, answer);
            cx.notify();
        }
    }

    fn misses_comment(&self) -> bool {
        matches!(&self.tried, Some(Ok(tried)) if tried.misses_comment)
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
        // Most of the time the user wants just this.
        let wish = self.wish.clone().or_else(|| {
            let misses = self.misses_comment();
            misses.then(|| t!("notes.feedback_misses").to_string())
        });
        if let Some(wish) = wish {
            input.update(cx, |input, cx| {
                let end = wish.len();
                input.set_value(wish, window, cx);
                input.set_selected_range(end..end, cx);
            });
        }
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
            self.wish = Some(text.clone());
            self.answer = None;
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
        let is_waiting = self.asked != Asked::Nothing;
        let (accept_text, improve_text) = if is_waiting {
            (t!("notes.keep_proposal"), t!("notes.change_feedback"))
        } else {
            (t!("notes.accept"), t!("notes.improve"))
        };
        let accept = Button::new("accept note")
            .small()
            .label(accept_text.to_string())
            .on_click(cx.listener(|card, _, _, cx| {
                let is_for_all = card.is_for_all;
                cx.emit(ProposalEvent::Accepted { is_for_all });
            }));
        let improve = Button::new("improve note")
            .small()
            .label(improve_text.to_string())
            .tooltip(t!("notes.improve_hint").to_string())
            .on_click(cx.listener(|card, _, window, cx| card.start_feedback(window, cx)));
        // The one that the user most likely wants stands out.
        let (accept, improve) = if is_waiting {
            (accept.outline(), improve.ghost())
        } else if self.misses_comment() {
            (accept.outline(), improve.primary())
        } else {
            (accept.primary(), improve.outline())
        };
        let edit = Button::new("edit proposal")
            .ghost()
            .small()
            .label(t!("notes.change_proposal").to_string())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProposalEvent::EditAsked)));
        let decline = Button::new("decline note")
            .ghost()
            .small()
            .label(t!("notes.decline").to_string())
            .tooltip(t!("notes.decline_hint").to_string())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProposalEvent::Declined)));
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(accept)
            .child(improve)
            .child(decline)
            .child(div().flex_1())
            .children(self.shows_pattern.then_some(edit))
    }

    /// Out of sight at first, because the lines it finds say more.
    fn show_pattern(&self, cx: &Context<Self>) -> Div {
        let text = if self.shows_pattern {
            t!("notes.hide_pattern")
        } else {
            t!("notes.show_pattern")
        };
        let toggle = Button::new("show pattern")
            .link()
            .small()
            .label(text.to_string())
            .on_click(cx.listener(|card, _, _, cx| {
                card.shows_pattern = !card.shows_pattern;
                cx.notify();
            }));
        let WrittenPattern { code, files } = &self.proposal.pattern;
        let files = if files.is_empty() {
            t!("notes.all_files").to_string()
        } else {
            files.clone()
        };
        let theme = cx.theme();
        let pattern = self.shows_pattern.then(|| {
            div()
                .w_full()
                .min_w_0()
                .text_xs()
                .text_color(theme.muted_foreground)
                .font_family(theme.mono_font_family.clone())
                .child(div().w_full().child(code.clone()))
                .child(files)
        });
        div()
            .flex()
            .flex_col()
            .items_start()
            .w_full()
            .child(toggle)
            .children(pattern)
    }

    /// What the agent does with the feedback. Null when there is none.
    fn show_progress(&self, cx: &Context<Self>) -> Option<Div> {
        let quiet = cx.theme().muted_foreground;
        if let (Asked::Nothing, Some(answer)) = (&self.asked, &self.answer) {
            let text = if answer.is_empty() {
                t!("notes.refused_without_reason")
            } else {
                t!("notes.refused", reason = answer)
            };
            return Some(div().child(text.to_string()));
        }
        let status = match &self.asked {
            Asked::Nothing => return None,
            Asked::Sending => None,
            Asked::Waiting(request, session) => Some(show_comment_status(
                request,
                *session,
                &t!("comment.request"),
                cx,
            )),
        };
        let text = match &self.wish {
            Some(wish) => t!("notes.better_asked_with", wish = wish),
            None => t!("notes.better_asked"),
        };
        let progress = div().text_color(quiet).child(text.to_string());
        Some(progress.children(status))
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
        let title = if self.is_better {
            t!("notes.better_proposal")
        } else {
            t!("notes.proposal")
        };
        let tried = match &self.tried {
            Some(tried) => show_tried(tried, cx),
            None => {
                let text = t!("notes.trying").to_string();
                div().text_color(quiet).child(text)
            }
        };
        let is_for_all = Checkbox::new("proposal for all repositories")
            .small()
            .label(t!("notes.for_all").to_string())
            .checked(self.is_for_all)
            .on_change(cx.listener(|card, is_for_all: &bool, _, cx| {
                card.is_for_all = *is_for_all;
                cx.notify();
            }));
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
            .child(div().text_color(quiet).child(title.to_string()))
            .child(self.proposal.text.clone())
            .child(tried)
            .children(self.tried.as_ref().map(|_| self.show_pattern(cx)))
            .child(is_for_all)
            .children(self.show_progress(cx))
            .child(choices)
    }
}
