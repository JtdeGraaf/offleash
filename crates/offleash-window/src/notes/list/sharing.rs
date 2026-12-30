//! Takes notes to a file and gets them from one.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    Context, Div, ParentElement as _, PathPromptOptions, SharedString, Styled as _, div,
};
use offleash_core::notes::{Import, NewNote, Note, plan_import, read_notes, write_notes};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::notes::cards::show_card;
use crate::notes::list::{NoteList, text_for_repository};

const FILE_NAME: &str = "offleash-notes.json";

impl NoteList {
    /// What the user looks at now.
    pub(super) fn export(&mut self, cx: &mut Context<Self>) {
        let notes: Vec<Note> = self.shown().cloned().collect();
        let folder = std::env::home_dir().unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&folder, Some(FILE_NAME));
        cx.spawn(async move |list, cx| {
            let saved = match chosen.await {
                Ok(Ok(Some(file))) => {
                    let to = file.display().to_string();
                    let count = notes.len();
                    let writing = run_in_background(cx, move || write_notes(&file, notes.iter()));
                    let written = writing.await.map_err(|error| error.text());
                    written.map(|()| t!("notes.exported", count = count, file = to).to_string())
                }
                // Such as a Linux desktop without a window to choose files.
                Ok(Err(reason)) => Err(reason.to_string()),
                Ok(Ok(None)) | Err(_) => return,
            };
            // The user can be somewhere else by now.
            let _ = list.update(cx, |list, cx| list.tell(saved, cx));
        })
        .detach();
    }

    /// The user sees what is in the file before anything is saved.
    pub(super) fn choose_import(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("notes.import").to_string().into()),
        });
        cx.spawn(async move |list, cx| {
            let read = match chosen.await {
                Ok(Ok(Some(files))) => {
                    let Some(file) = files.into_iter().next() else {
                        return;
                    };
                    let reading = run_in_background(cx, move || read_notes(&file));
                    reading.await.map_err(|error| error.text())
                }
                Ok(Err(reason)) => Err(reason.to_string()),
                Ok(Ok(None)) | Err(_) => return,
            };
            let _ = list.update(cx, |list, cx| match read {
                Ok(shared) => {
                    (list.importing, list.told) = (Some(shared), None);
                    cx.notify();
                }
                Err(problem) => list.tell(Err(problem), cx),
            });
        })
        .detach();
    }

    fn tell(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        (self.told, self.problem) = match result {
            Ok(text) => (Some(text.into()), None),
            Err(problem) => (None, Some(SharedString::from(problem))),
        };
        cx.notify();
    }

    fn import(&mut self, new: Vec<NewNote>, cx: &mut Context<Self>) {
        let text = t!("notes.imported", count = new.len()).to_string();
        // A second click finds nothing to import.
        self.importing = None;
        self.change(
            move |store| store.add_all(&new),
            move |list, cx| list.tell(Ok(text), cx),
            cx,
        );
        cx.notify();
    }

    /// Null when the user is not importing.
    pub(super) fn show_import(&self, cx: &Context<Self>) -> Option<Div> {
        let shared = self.importing.as_ref()?;
        let read = self.read.as_ref()?;
        let Import {
            new,
            known,
            unknown_repositories,
        } = plan_import(shared, &read.notes, &read.repositories, &self.filter);
        let quiet = cx.theme().muted_foreground;
        let title = t!("notes.import_title", count = new.len()).to_string();
        let rows = new.iter().map(|note| {
            let place = text_for_repository(note.repository.as_deref());
            let place = div().flex_none().text_color(quiet).child(place);
            let pattern = div()
                .text_xs()
                .text_color(quiet)
                .font_family(cx.theme().mono_font_family.clone())
                .child(note.pattern.code.clone());
            let text = div().flex_1().min_w_0();
            let text = text.child(note.text.clone()).child(pattern);
            div().flex().w_full().gap_4().child(text).child(place)
        });
        let rows: Vec<Div> = rows.collect();
        let known = (known > 0).then(|| t!("notes.import_known", count = known).to_string());
        let unknown = (!unknown_repositories.is_empty()).then(|| {
            let names: Vec<&str> = unknown_repositories.iter().map(String::as_str).collect();
            t!("notes.import_unknown", names = names.join(", ")).to_string()
        });
        let hints = [known, unknown].into_iter().flatten();
        let hints = hints.map(|text| div().text_color(quiet).child(text));
        let hints: Vec<Div> = hints.collect();
        let accept = (!new.is_empty()).then(|| {
            Button::new("accept import")
                .primary()
                .small()
                .label(t!("notes.import_accept").to_string())
                .on_click(cx.listener(move |list, _, _, cx| list.import(new.clone(), cx)))
        });
        let cancel = Button::new("cancel import")
            .ghost()
            .small()
            .label(t!("notes.stop_changing").to_string())
            .on_click(cx.listener(|list, _, _, cx| {
                list.importing = None;
                cx.notify();
            }));
        let content = div()
            .flex()
            .flex_col()
            .gap_2()
            .whitespace_normal()
            .child(title)
            .children(rows)
            .children(hints)
            .child(div().flex().gap_2().children(accept).child(cancel));
        Some(show_card(content, cx).mx_0())
    }
}
