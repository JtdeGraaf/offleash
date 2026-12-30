//! The fields of one note. It shows what the pattern finds while the user changes it.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, rems,
};
use offleash_core::notes::{CommentedCode, Finder, NewNote, Tried, WrittenPattern, try_pattern};
use offleash_core::version::Version;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;

const LABEL_WIDTH_REMS: f32 = 6.;
const MOST_HEIGHT_OF_FOUND_REMS: f32 = 12.;
/// So a pattern is not tried after each letter.
const PAUSE_BEFORE_TRYING: Duration = Duration::from_millis(300);

/// The code to try a pattern on.
#[derive(Clone)]
pub(super) struct TriedOn {
    pub(super) root: PathBuf,
    pub(super) version: Version,
    /// Null for a note that is already saved.
    pub(super) commented: Option<CommentedCode>,
    pub(super) most_found: usize,
}

pub(super) enum FormEvent {
    Saved(NewNote),
    /// This note says the same already.
    SameChosen(i64),
    /// The user can still decide about it later.
    Closed,
    Dropped,
}

impl EventEmitter<FormEvent> for NoteForm {}

pub(super) struct NoteForm {
    text: Entity<InputState>,
    code: Entity<InputState>,
    files: Entity<InputState>,
    /// The one that it can count for alone. Null when that is not known.
    repository: Option<String>,
    is_for_all: bool,
    /// The user changes a note that they have.
    is_saved: bool,
    /// What it was filled in with. Until the user changes it, a better one takes its place.
    filled_in: String,
    /// Something about where the pattern comes from.
    hint: Option<SharedString>,
    /// A note that finds the same code already.
    same: Option<i64>,
    tried_on: Option<TriedOn>,
    tried: Option<Result<Tried, SharedString>>,
    /// Filled in with the next frame, unless the user wrote one.
    proposed: Option<WrittenPattern>,
    problem: Option<SharedString>,
    trying: Option<Task<()>>,
    /// Of the form with its fields.
    focus: FocusHandle,
    /// Only once it is on screen. Before that, the window takes the focus back.
    wants_focus: bool,
    _events: Vec<Subscription>,
}

impl NoteForm {
    pub(super) fn new(
        note: NewNote,
        is_saved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut events = Vec::new();
        let mut field = |value: String, example: String| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(example));
            input.update(cx, |input, cx| input.set_value(value, window, cx));
            events.push(cx.subscribe(&input, |form, _, event, cx| match event {
                InputEvent::PressEnter { .. } => form.save(cx),
                InputEvent::Change => form.try_soon(cx),
                InputEvent::Focus | InputEvent::Blur => {}
            }));
            input
        };
        let WrittenPattern { code, files } = note.pattern;
        let filled_in = code.clone();
        // The field has one line.
        let text = note.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = field(text, String::new());
        let code = field(code, t!("notes.pattern_example").to_string());
        let files = field(files, t!("notes.files_example").to_string());
        code.update(cx, |code, cx| {
            // The user goes on after what is there.
            let end = code.value().len();
            code.set_selected_range(end..end, cx);
        });
        Self {
            text,
            code,
            files,
            is_for_all: note.repository.is_none(),
            repository: note.repository,
            is_saved,
            filled_in,
            hint: None,
            same: None,
            tried_on: None,
            tried: None,
            proposed: None,
            problem: None,
            trying: None,
            focus: cx.focus_handle(),
            wants_focus: true,
            _events: events,
        }
    }

    pub(super) fn try_on(&mut self, code: TriedOn, cx: &mut Context<Self>) {
        self.tried_on = Some(code);
        self.try_soon(cx);
    }

    pub(super) fn tell(&mut self, hint: String, cx: &mut Context<Self>) {
        self.hint = Some(hint.into());
        cx.notify();
    }

    pub(super) fn offer_same(&mut self, note: i64, cx: &mut Context<Self>) {
        self.same = Some(note);
        cx.notify();
    }

    pub(super) fn show_problem(&mut self, problem: String, cx: &mut Context<Self>) {
        self.problem = Some(problem.into());
        cx.notify();
    }

    /// What the user wrote stays.
    pub(super) fn propose(&mut self, pattern: WrittenPattern, cx: &mut Context<Self>) {
        if !self.is_changed(cx) {
            self.proposed = Some(pattern);
            cx.notify();
        }
    }

    fn has_pattern(&self, cx: &App) -> bool {
        !self.code.read(cx).value().trim().is_empty()
    }

    fn is_changed(&self, cx: &App) -> bool {
        self.has_pattern(cx) && *self.code.read(cx).value() != *self.filled_in
    }

    fn fill_in(&mut self, pattern: WrittenPattern, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_changed(cx) {
            return;
        }
        self.filled_in.clone_from(&pattern.code);
        for (field, value) in [(&self.code, pattern.code), (&self.files, pattern.files)] {
            field.update(cx, |field, cx| field.set_value(value, window, cx));
        }
        self.hint = Some(t!("notes.proposed").to_string().into());
        self.try_soon(cx);
    }

    fn written(&self, cx: &App) -> NewNote {
        let value = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let repository = self.repository.clone().filter(|_| !self.is_for_all);
        NewNote {
            text: value(&self.text),
            pattern: WrittenPattern {
                // A space at the end can be a part of it.
                code: self.code.read(cx).value().to_string(),
                files: value(&self.files),
            },
            repository,
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let note = self.written(cx);
        let problem = if note.text.is_empty() {
            Some(t!("notes.no_text").to_string())
        } else {
            Finder::new(&note.pattern).err().map(|error| error.text())
        };
        match problem {
            Some(problem) => self.show_problem(problem, cx),
            None => cx.emit(FormEvent::Saved(note)),
        }
    }

    fn try_soon(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        cx.notify();
        let pattern = self.written(cx).pattern;
        let tried_on = self.tried_on.clone().filter(|_| self.has_pattern(cx));
        let Some(code) = tried_on else {
            (self.tried, self.trying) = (None, None);
            return;
        };
        // One that was started earlier is about another pattern.
        self.trying = Some(cx.spawn(async move |form, cx| {
            cx.background_executor().timer(PAUSE_BEFORE_TRYING).await;
            let trying = run_in_background(cx, move || {
                let commented = code.commented.as_ref();
                try_pattern(
                    &pattern,
                    &code.root,
                    &code.version,
                    commented,
                    code.most_found,
                )
            });
            let tried = trying.await;
            let _ = form.update(cx, |form, cx| {
                form.tried = Some(tried.map_err(|error| error.text().into()));
                form.trying = None;
                cx.notify();
            });
        }));
    }

    fn show_tried(&self, cx: &App) -> Option<Div> {
        let theme = cx.theme();
        let tried = match self.tried.as_ref()? {
            Ok(tried) => tried,
            Err(problem) => return Some(div().text_color(theme.danger).child(problem.clone())),
        };
        let missed = tried.misses_comment.then(|| {
            div()
                .text_color(theme.warning)
                .child(t!("notes.misses_comment").to_string())
        });
        let count = tried.found.len();
        let count = match (count, tried.has_more) {
            (0, _) => t!("notes.finds_nothing"),
            (_, true) => t!("notes.finds_more", count = count),
            (_, false) => t!("notes.finds", count = count),
        };
        let quiet = theme.muted_foreground;
        let lines = tried.found.iter().map(|found| {
            let place = format!("{}:{}", found.place.path, found.place.line);
            let place = div().flex_none().text_color(quiet).child(place);
            let code = div().min_w_0().truncate().child(found.code.clone());
            div().flex().w_full().gap_3().child(place).child(code)
        });
        let lines = div()
            .id("found by note")
            .max_h(rems(MOST_HEIGHT_OF_FOUND_REMS))
            .overflow_y_scroll()
            .font_family(theme.mono_font_family.clone())
            .text_xs()
            .children(lines);
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(missed)
                .child(div().text_color(quiet).child(count.to_string()))
                .child(lines),
        )
    }

    fn show_buttons(&self, cx: &Context<Self>) -> Div {
        let save = Button::new("save note")
            .primary()
            .small()
            .label(t!("notes.save").to_string())
            .on_click(cx.listener(|form, _, _, cx| form.save(cx)));
        let same = self.same.map(|note| {
            Button::new("count with same note")
                .primary()
                .small()
                .label(t!("notes.count_with_same").to_string())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(FormEvent::SameChosen(note))))
        });
        let cancel_text = if self.is_saved {
            t!("notes.stop_changing")
        } else {
            t!("notes.cancel")
        };
        let cancel = Button::new("drop note")
            .ghost()
            .small()
            .label(cancel_text.to_string())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(FormEvent::Dropped)));
        div()
            .flex()
            .gap_2()
            .children(same)
            .child(save)
            .child(cancel)
    }

    /// Null when there is only one choice.
    fn show_scope(&self, cx: &Context<Self>) -> Option<Checkbox> {
        self.repository.as_ref()?;
        Some(
            Checkbox::new("note for all repositories")
                .small()
                .label(t!("notes.for_all").to_string())
                .checked(self.is_for_all)
                .on_change(cx.listener(|form, is_for_all: &bool, _, cx| {
                    form.is_for_all = *is_for_all;
                    cx.notify();
                })),
        )
    }
}

impl Focusable for NoteForm {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NoteForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.wants_focus) {
            cx.defer_in(window, |form, window, cx| {
                form.code.focus_handle(cx).focus(window, cx);
            });
        }
        if let Some(pattern) = self.proposed.take() {
            cx.defer_in(window, |form, window, cx| {
                form.fill_in(pattern, window, cx);
            });
        }
        let theme = cx.theme();
        let code_font = theme.mono_font_family.clone();
        let ui_font = theme.font_family.clone();
        let field = |id: &'static str, name: String, font: &SharedString, input| {
            let input = Input::new(input).id(id).small().aria_label(name.clone());
            let name = div()
                .flex_none()
                .w(rems(LABEL_WIDTH_REMS))
                .text_color(theme.muted_foreground)
                .child(name);
            let input_box = div().flex_1().min_w_0().font_family(font.clone());
            let input = input_box.child(input);
            div().flex().items_center().gap_2().child(name).child(input)
        };
        let hint = self.hint.clone();
        let hint = hint.map(|hint| div().text_color(theme.muted_foreground).child(hint));
        let problem = self.problem.clone();
        let problem = problem.map(|text| div().text_color(theme.danger).child(text));
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap_2()
            .whitespace_normal()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(FormEvent::Closed);
                }
            }))
            .children(hint)
            .child(field(
                "note text",
                t!("notes.text").to_string(),
                &ui_font,
                &self.text,
            ))
            .child(field(
                "note pattern",
                t!("notes.pattern").to_string(),
                &code_font,
                &self.code,
            ))
            .child(field(
                "note files",
                t!("notes.files").to_string(),
                &code_font,
                &self.files,
            ))
            .children(self.show_tried(cx))
            .children(self.show_scope(cx))
            .children(problem)
            .child(self.show_buttons(cx))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, VisualTestContext, init, px, size};

    use super::*;

    #[gpui_kit::test]
    fn a_better_proposal_takes_the_place_of_one_that_the_user_left_as_it_was(
        cx: &mut TestAppContext,
    ) {
        cx.update(init);
        let written = |code: &str| WrittenPattern {
            code: code.to_owned(),
            files: "*.java".to_owned(),
        };
        let note = NewNote {
            text: "Use our date helper".to_owned(),
            pattern: written(""),
            repository: None,
        };
        let mut form = None;
        let window = cx.open_window(size(px(800.), px(600.)), |window, cx| {
            let view = cx.new(|cx| NoteForm::new(note, false, window, cx));
            form = Some(view.clone());
            Root::new(view, window, cx)
        });
        let (form, cx) = (
            form.unwrap(),
            VisualTestContext::from_window(window.into(), cx),
        );
        let cx = cx.into_mut();
        let propose = |code: &str, cx: &mut VisualTestContext| {
            form.update(cx, |form, cx| form.propose(written(code), cx));
            cx.update(|window, cx| window.render_frame(cx));
            cx.run_until_parked();
            form.read_with(cx, |form, cx| form.written(cx).pattern)
        };

        assert_eq!(propose("misses", cx), written("misses"));
        assert_eq!(propose("finds", cx), written("finds"));
        cx.update(|window, cx| window.input(" it", cx));
        assert_eq!(propose("another", cx), written("finds it"));
    }
}
