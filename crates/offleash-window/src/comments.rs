use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffAnnotation, DiffLinePosition, DiffLineRange};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, SharedString, Styled as _, Subscription, Window,
    div,
};
use rust_i18n::t;

const DRAFT_ID: &str = "draft";
const SAVED_ID: &str = "comment";

/// The comments on a review. They are gone when the window closes; storing them comes later.
#[derive(Default)]
pub struct Comments {
    saved: Vec<Comment>,
    draft: Option<Draft>,
}

struct Comment {
    position: DiffLinePosition,
    text: SharedString,
}

struct Draft {
    position: DiffLinePosition,
    input: Entity<InputState>,
    _enter: Subscription,
}

impl Comments {
    /// Shows the comments between the lines, with a button on each line to add one.
    pub fn show_in(comments: &Entity<Self>, diff: Diff, cx: &App) -> Diff {
        let started = comments.clone();
        let shown = comments.clone();
        diff.annotations(comments.read(cx).places())
            .on_add_annotation(move |range, window, cx| {
                started.update(cx, |comments, cx| comments.start(range, window, cx));
            })
            .render_annotation(move |annotation, _, cx| {
                shown.update(cx, |comments, cx| comments.show(annotation.id(), cx))
            })
    }

    fn places(&self) -> Vec<DiffAnnotation> {
        let saved = self.saved.iter().enumerate().map(|(number, comment)| {
            DiffAnnotation::line((SAVED_ID, number), comment.position.clone())
        });
        let draft = self
            .draft
            .iter()
            .map(|draft| DiffAnnotation::line(DRAFT_ID, draft.position.clone()));
        saved.chain(draft).collect()
    }

    fn start(&mut self, range: &DiffLineRange, window: &mut Window, cx: &mut Context<Self>) {
        let position = DiffLinePosition::new(range.path().clone(), range.end_side(), range.end());
        if let Some(draft) = &mut self.draft {
            // Text that was already typed moves along to the new line.
            draft.position = position;
            draft.input.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }

        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("comment.placeholder").to_string())
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let enter = cx.subscribe(&input, |comments, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                comments.save(cx);
            }
        });
        self.draft = Some(Draft {
            position,
            input,
            _enter: enter,
        });
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        let text = draft.input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }

        self.saved.push(Comment {
            position: draft.position.clone(),
            text: text.into(),
        });
        self.draft = None;
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.draft = None;
        cx.notify();
    }

    fn show(&self, id: &ElementId, cx: &Context<Self>) -> AnyElement {
        let content = match (id, &self.draft) {
            (ElementId::NamedInteger(_, number), _) => {
                let comment = &self.saved[*number as usize];
                div().child(comment.text.clone()).into_any_element()
            }
            (_, Some(draft)) => self.show_draft(draft, cx),
            (_, None) => return div().into_any_element(),
        };
        div()
            .mx_4()
            .my_2()
            .p_3()
            .rounded(cx.theme().radius_lg)
            .bg(cx.theme().muted)
            .font_family(cx.theme().font_family.clone())
            .text_size(cx.theme().font_size)
            .child(content)
            .into_any_element()
    }

    fn show_draft(&self, draft: &Draft, cx: &Context<Self>) -> AnyElement {
        let save = Button::new("save-comment")
            .primary()
            .small()
            .label(t!("comment.save").to_string())
            .on_click(cx.listener(|comments, _, _, cx| comments.save(cx)));
        let cancel = Button::new("cancel-comment")
            .ghost()
            .small()
            .label(t!("comment.cancel").to_string())
            .on_click(cx.listener(|comments, _, _, cx| comments.cancel(cx)));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .on_key_down(cx.listener(|comments, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    comments.cancel(cx);
                }
            }))
            .child(Input::new(&draft.input))
            .child(div().flex().gap_2().child(save).child(cancel))
            .into_any_element()
    }
}
