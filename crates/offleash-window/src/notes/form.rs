//! The fields of one note. It shows what the pattern finds while the user changes it.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Task, Window, div, rems,
};
use offleash_core::notes::{
    CommentedCode, Finder, NewNote, Proposal, Tried, WrittenPattern, try_pattern,
};
use offleash_core::version::Version;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::notes::choice::show_choice;
use crate::notes::list::text_for_repository;
use crate::notes::tried::show_tried;

const LABEL_WIDTH_REMS: f32 = 6.;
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
    Closed,
}

impl EventEmitter<FormEvent> for NoteForm {}

/// Where the user starts to type.
#[derive(Clone, Copy)]
pub(super) enum FirstField {
    Text,
    Pattern,
}

#[derive(Clone)]
struct FilledIn {
    text: String,
    pattern: WrittenPattern,
}

impl FilledIn {
    fn new(text: &str, pattern: WrittenPattern) -> Self {
        Self {
            // The field has one line.
            text: text.split_whitespace().collect::<Vec<_>>().join(" "),
            pattern,
        }
    }
}

pub(super) struct NoteForm {
    text: Entity<InputState>,
    code: Entity<InputState>,
    files: Entity<InputState>,
    /// The one that it can count for alone. Null when that is not known.
    repository: Option<String>,
    is_for_all: bool,
    /// The folders of those that the user can choose. Empty when it is only this one or all of them.
    repositories: Vec<String>,
    starts_with: FirstField,
    /// The agent proposes one, so nobody has to know what it is.
    shows_pattern: bool,
    /// What it was filled in with. What the user didn't change makes place for something better.
    filled_in: FilledIn,
    /// Something about where the pattern comes from.
    hint: Option<SharedString>,
    tried_on: Option<TriedOn>,
    most_found: usize,
    tried: Option<Result<Tried, SharedString>>,
    /// Filled in with the next frame.
    proposed: Option<FilledIn>,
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
        starts_with: FirstField,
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
        let filled_in = FilledIn::new(&note.text, note.pattern);
        let FilledIn { text, pattern } = filled_in.clone();
        let text = field(text, String::new());
        let code = field(pattern.code, t!("notes.pattern_example").to_string());
        let files = field(pattern.files, t!("notes.files_example").to_string());
        for field in [&text, &code] {
            field.update(cx, |field, cx| {
                // The user goes on after what is there.
                let end = field.value().len();
                field.set_selected_range(end..end, cx);
            });
        }
        Self {
            text,
            code,
            files,
            is_for_all: note.repository.is_none(),
            repository: note.repository,
            repositories: Vec::new(),
            starts_with,
            shows_pattern: matches!(starts_with, FirstField::Pattern),
            filled_in,
            hint: None,
            tried_on: None,
            most_found: 0,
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

    /// It is tried on the chosen one.
    pub(super) fn offer_repositories(
        &mut self,
        repositories: Vec<String>,
        most_found: usize,
        cx: &mut Context<Self>,
    ) {
        self.repositories = repositories;
        self.most_found = most_found;
        self.choose_repository(self.repository.clone(), cx);
    }

    fn choose_repository(&mut self, repository: Option<String>, cx: &mut Context<Self>) {
        self.is_for_all = repository.is_none();
        // Without a repository there is no code to try it on.
        self.tried_on = repository.as_ref().map(|folder| TriedOn {
            root: folder.into(),
            version: Version::Worktree,
            commented: None,
            most_found: self.most_found,
        });
        self.repository = repository;
        self.try_soon(cx);
    }

    pub(super) fn tell(&mut self, hint: String, cx: &mut Context<Self>) {
        self.hint = Some(hint.into());
        cx.notify();
    }

    pub(super) fn show_problem(&mut self, problem: String, cx: &mut Context<Self>) {
        self.problem = Some(problem.into());
        cx.notify();
    }

    /// What the user wrote stays.
    pub(super) fn propose(&mut self, proposal: &Proposal, cx: &mut Context<Self>) {
        self.proposed = Some(FilledIn::new(&proposal.text, proposal.pattern.clone()));
        cx.notify();
    }

    fn has_pattern(&self, cx: &App) -> bool {
        !self.code.read(cx).value().trim().is_empty()
    }

    /// Each field, with what it was filled in with.
    fn fields(&self) -> [(&Entity<InputState>, &String); 3] {
        let FilledIn { text, pattern } = &self.filled_in;
        [
            (&self.text, text),
            (&self.code, &pattern.code),
            (&self.files, &pattern.files),
        ]
    }

    /// Whether the user would lose something without the form.
    pub(super) fn is_changed(&self, cx: &App) -> bool {
        let mut fields = self.fields().into_iter();
        fields.any(|(field, filled_in)| *field.read(cx).value() != **filled_in)
    }

    fn fill_in(&mut self, better: FilledIn, window: &mut Window, cx: &mut Context<Self>) {
        let values = [&better.text, &better.pattern.code, &better.pattern.files];
        for ((field, filled_in), value) in self.fields().into_iter().zip(values) {
            let written = field.read(cx).value();
            if *written == **filled_in || written.trim().is_empty() {
                field.update(cx, |field, cx| field.set_value(value.clone(), window, cx));
            }
        }
        self.filled_in = better;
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
        } else if note.pattern.has_code() {
            Finder::new(&note.pattern).err().map(|error| error.text())
        } else {
            // An agent can propose one later.
            None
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

    fn show_buttons(&self, cx: &Context<Self>) -> Div {
        let save = Button::new("save note")
            .primary()
            .small()
            .label(t!("notes.save").to_string())
            .on_click(cx.listener(|form, _, _, cx| form.save(cx)));
        let cancel = Button::new("drop note")
            .ghost()
            .small()
            .label(t!("notes.stop_changing").to_string())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(FormEvent::Closed)));
        div().flex().gap_2().child(save).child(cancel)
    }

    /// Null when there is only one choice.
    fn show_scope(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.repositories.is_empty() {
            let repositories = self.repositories.iter().map(Some);
            let choices = [None].into_iter().chain(repositories);
            let choices = choices.map(|folder| {
                let text = text_for_repository(folder.map(String::as_str));
                (text, folder.cloned())
            });
            let choices = choices.collect();
            let chosen = &self.repository;
            let choice = show_choice(
                "note repository",
                choices,
                chosen,
                Self::choose_repository,
                cx,
            );
            return Some(div().flex().child(choice).into_any_element());
        }
        self.repository.as_ref()?;
        let is_for_all = Checkbox::new("note for all repositories")
            .small()
            .label(t!("notes.for_all").to_string())
            .checked(self.is_for_all)
            .on_change(cx.listener(|form, is_for_all: &bool, _, cx| {
                form.is_for_all = *is_for_all;
                cx.notify();
            }));
        Some(is_for_all.into_any_element())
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
                let first = match form.starts_with {
                    FirstField::Text => &form.text,
                    FirstField::Pattern => &form.code,
                };
                first.focus_handle(cx).focus(window, cx);
            });
        }
        if let Some(better) = self.proposed.take() {
            cx.defer_in(window, |form, window, cx| {
                form.fill_in(better, window, cx);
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
        let pattern = self.shows_pattern.then(|| {
            let name = t!("notes.pattern").to_string();
            field("note pattern", name, &code_font, &self.code)
        });
        let files = self.shows_pattern.then(|| {
            let name = t!("notes.files").to_string();
            field("note files", name, &code_font, &self.files)
        });
        let text = if self.shows_pattern {
            t!("notes.hide_pattern")
        } else {
            t!("notes.show_pattern")
        };
        let toggle = Button::new("show note pattern")
            .link()
            .small()
            .label(text.to_string())
            .on_click(cx.listener(|form, _, _, cx| {
                form.shows_pattern = !form.shows_pattern;
                cx.notify();
            }));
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
            .children(pattern)
            .children(files)
            .child(div().flex().child(toggle))
            .children(self.tried.as_ref().map(|tried| show_tried(tried, cx)))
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
        let written = |text: &str, code: &str, files: &str| NewNote {
            text: text.to_owned(),
            pattern: WrittenPattern {
                code: code.to_owned(),
                files: files.to_owned(),
            },
            repository: None,
        };
        let note = written("not like this", "", "*.java");
        let mut form = None;
        let window = cx.open_window(size(px(800.), px(600.)), |window, cx| {
            let view = cx.new(|cx| NoteForm::new(note, FirstField::Pattern, window, cx));
            form = Some(view.clone());
            Root::new(view, window, cx)
        });
        let (form, cx) = (
            form.unwrap(),
            VisualTestContext::from_window(window.into(), cx),
        );
        let cx = cx.into_mut();
        let propose = |text: &str, code: &str, files: &str, cx: &mut VisualTestContext| {
            let NewNote { text, pattern, .. } = written(text, code, files);
            let proposal = Proposal {
                comment: 1,
                text,
                pattern,
            };
            form.update(cx, |form, cx| form.propose(&proposal, cx));
            cx.update(|window, cx| window.render_frame(cx));
            cx.run_until_parked();
            form.read_with(cx, |form, cx| (form.written(cx), form.is_changed(cx)))
        };

        let shown = propose("Use our helper", "misses", "*.java", cx);
        assert_eq!(
            shown,
            (written("Use our helper", "misses", "*.java"), false)
        );
        let shown = propose("Use our date helper", "finds", "*.ts", cx);
        assert_eq!(
            shown,
            (written("Use our date helper", "finds", "*.ts"), false)
        );
        cx.update(|window, cx| window.input(" it", cx));
        let shown = propose("Another", "another", "", cx);
        assert_eq!(shown, (written("Another", "finds it", ""), true));
    }
}
