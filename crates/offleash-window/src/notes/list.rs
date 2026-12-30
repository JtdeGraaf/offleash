//! All notes of the user in one place, to see, change and delete them.

use std::path::{Path, PathBuf};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    AppContext as _, Context, Div, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, rems,
};
use offleash_core::database::DatabaseError;
use offleash_core::notes::{NewNote, Note, NoteStore};
use offleash_core::settings::SettingsFile;
use offleash_core::version::Version;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::notes::cards::show_delete;
use crate::notes::form::{FirstField, FormEvent, NoteForm, TriedOn};
use crate::notes::text_for_times;

/// Longer lines are hard to follow.
const WIDEST_REMS: f32 = 60.;

/// The user wants to go back to where they were.
pub struct ListLeft;

impl EventEmitter<ListLeft> for NoteList {}

pub struct NoteList {
    data_folder: PathBuf,
    /// Null until they are read.
    read: Option<ReadNotes>,
    form: Option<OpenForm>,
    /// The next click deletes it.
    deleting: Option<i64>,
    problem: Option<SharedString>,
}

struct ReadNotes {
    notes: Vec<Note>,
    most_found: usize,
}

struct OpenForm {
    note: i64,
    form: Entity<NoteForm>,
    _events: Subscription,
}

impl NoteList {
    pub fn new(data_folder: &Path, cx: &mut Context<Self>) -> Self {
        let list = Self {
            data_folder: data_folder.to_owned(),
            read: None,
            form: None,
            deleting: None,
            problem: None,
        };
        list.change(|_| Ok(()), |_, _| {}, cx);
        list
    }

    /// Reads them again after the change.
    fn change(
        &self,
        change: impl FnOnce(&mut NoteStore) -> Result<(), DatabaseError> + Send + 'static,
        finish: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let data_folder = self.data_folder.clone();
        let changing = run_in_background(cx, move || {
            let read = NoteStore::open(&data_folder).and_then(|mut store| {
                change(&mut store)?;
                store.read_all()
            });
            let settings = SettingsFile::in_folder(&data_folder).read();
            Ok::<_, String>(ReadNotes {
                notes: read.map_err(|error| error.text())?,
                most_found: settings.map_err(|error| error.text())?.notes.most_found,
            })
        });
        cx.spawn(async move |list, cx| {
            let changed = changing.await;
            let _ = list.update(cx, |list, cx| {
                match changed {
                    Ok(read) => {
                        (list.read, list.problem) = (Some(read), None);
                        finish(list, cx);
                    }
                    Err(problem) => list.problem = Some(problem.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_form(&mut self, note: &Note, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.form.as_ref();
        if open.is_some_and(|open| open.form.read(cx).is_changed(cx)) {
            self.problem = Some(t!("notes.finish_first").to_string().into());
            cx.notify();
            return;
        }
        let written = NewNote {
            text: note.text.clone(),
            pattern: note.pattern.clone(),
            repository: note.repository.clone(),
        };
        let most_found = self.read.as_ref().map_or(0, |read| read.most_found);
        // One for all repositories has no code to try it on.
        let tried_on = note.repository.as_ref().map(|folder| TriedOn {
            root: folder.into(),
            version: Version::Worktree,
            commented: None,
            most_found,
        });
        let form = cx.new(|cx| {
            let mut form = NoteForm::new(written, FirstField::Text, window, cx);
            if let Some(tried_on) = tried_on {
                form.try_on(tried_on, cx);
            }
            form
        });
        let id = note.id;
        let events = cx.subscribe(&form, move |list, _, event, cx| match event {
            FormEvent::Saved(note) => {
                let note = note.clone();
                let close = |list: &mut Self, _: &mut Context<Self>| list.form = None;
                list.change(move |store| store.edit(id, &note), close, cx);
            }
            FormEvent::Closed => {
                list.form = None;
                cx.notify();
            }
        });
        self.deleting = None;
        self.form = Some(OpenForm {
            note: id,
            form,
            _events: events,
        });
        cx.notify();
    }

    fn delete(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.deleting == Some(id) {
            self.deleting = None;
            self.change(move |store| store.delete(id), |_, _| {}, cx);
        } else {
            self.deleting = Some(id);
        }
        cx.notify();
    }

    fn show_note(&self, note: &Note, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let card = div()
            .flex()
            .flex_col()
            .gap_1()
            .py_2()
            .border_b_1()
            .border_color(theme.border);
        let open = self.form.as_ref().filter(|open| open.note == note.id);
        if let Some(open) = open {
            return card.child(open.form.clone());
        }
        let (id, number, edited) = (note.id, note.id as usize, note.clone());
        let change = Button::new(("change note", number))
            .outline()
            .small()
            .label(t!("notes.change").to_string())
            .on_click(cx.listener(move |list, _, window, cx| {
                list.open_form(&edited, window, cx);
            }));
        let delete = show_delete(("delete note", number).into(), self.deleting == Some(id))
            .on_click(cx.listener(move |list, _, _, cx| list.delete(id, cx)));
        let files = if note.pattern.files.is_empty() {
            t!("notes.all_files").to_string()
        } else {
            note.pattern.files.clone()
        };
        let repository = note.repository.as_deref().map_or_else(
            || t!("notes.all_repositories").to_string(),
            |folder| name_of(folder).to_owned(),
        );
        let fine = (note.fine_count > 0)
            .then(|| t!("notes.fine_count", count = note.fine_count).to_string());
        let details = [
            Some(repository),
            Some(files),
            Some(text_for_times(note).to_string()),
            fine,
        ];
        let details = details
            .into_iter()
            .flatten()
            .filter(|text| !text.is_empty());
        let details = details.map(|text| div().child(text));
        let texts = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap_1()
            .whitespace_normal()
            .child(note.text.clone())
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .font_family(theme.mono_font_family.clone())
                    .child(note.pattern.code.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_4()
                    .text_color(theme.muted_foreground)
                    .children(details),
            );
        let work = div().flex().flex_none().gap_2().child(change).child(delete);
        card.child(div().flex().gap_4().child(texts).child(work))
    }
}

/// The last part of a folder.
fn name_of(folder: &str) -> &str {
    folder.rsplit(['/', '\\']).next().unwrap_or(folder)
}

impl Render for NoteList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let back = Button::new("leave notes")
            .ghost()
            .small()
            .icon(IconName::ChevronLeft)
            .label(t!("notes.back").to_string())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ListLeft)));
        let title = div().text_base().child(t!("notes.title").to_string());
        let problem = self.problem.clone();
        let problem = problem.map(|text| div().text_color(cx.theme().danger).child(text));
        let notes = self.read.as_ref().map(|read| &read.notes);
        let hint = match notes {
            Some(notes) if notes.is_empty() => t!("notes.nothing"),
            _ => t!("notes.list_hint"),
        };
        let hint = div()
            .whitespace_normal()
            .text_color(cx.theme().muted_foreground)
            .child(hint.to_string());
        let rows = notes.into_iter().flatten();
        let rows: Vec<Div> = rows.map(|note| self.show_note(note, cx)).collect();
        div()
            .id("notes")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .w_full()
                    .max_w(rems(WIDEST_REMS))
                    .p_4()
                    .child(div().flex().items_center().gap_2().child(back).child(title))
                    .children(problem)
                    .child(hint)
                    .child(div().flex().flex_col().children(rows)),
            )
    }
}
