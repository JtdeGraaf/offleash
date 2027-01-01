//! All notes of the user in one place, to see, change and delete them.

mod sharing;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    Anchor, AnyElement, AppContext as _, Context, Div, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, rems,
};
use offleash_core::database::DatabaseError;
use offleash_core::notes::{
    NewNote, Note, NoteFilter, NoteStore, ProposedPattern, SharedNote, Tried, WrittenPattern,
    name_of_repository, try_pattern,
};
use offleash_core::settings::SettingsFile;
use offleash_core::trust::find_repository;
use offleash_core::version::Version;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::menus::{menu_item, show_more};
use crate::notes::cards::{show_card, show_delete};
use crate::notes::choice::show_choice;
use crate::notes::form::{FirstField, FormEvent, NoteForm};
use crate::notes::text_for_times;
use crate::notes::tried::show_tried;
use crate::sections::WIDEST_REMS;

/// The user wants to go back to where they were.
pub struct ListLeft;

impl EventEmitter<ListLeft> for NoteList {}

pub struct NoteList {
    data_folder: PathBuf,
    /// Null until they are read.
    read: Option<ReadNotes>,
    filter: NoteFilter,
    /// What is in the file that the user imports.
    importing: Option<Vec<SharedNote>>,
    /// What the pattern that an agent proposes finds, by the number of the note.
    tried: BTreeMap<i64, TriedPattern>,
    form: Option<OpenForm>,
    /// The next click deletes it.
    deleting: Option<i64>,
    /// What the last export or import did.
    told: Option<SharedString>,
    problem: Option<SharedString>,
}

struct TriedPattern {
    pattern: WrittenPattern,
    /// Null until it was tried.
    result: Option<Result<Tried, SharedString>>,
}

struct ReadNotes {
    notes: Vec<Note>,
    /// The folders of those in the inbox, and of those with a note.
    repositories: Vec<String>,
    most_found: usize,
}

struct OpenForm {
    /// Null for a new one.
    note: Option<i64>,
    form: Entity<NoteForm>,
    is_saving: bool,
    _events: Subscription,
}

impl NoteList {
    pub fn new(data_folder: &Path, cx: &mut Context<Self>) -> Self {
        let list = Self {
            data_folder: data_folder.to_owned(),
            read: None,
            filter: NoteFilter::All,
            importing: None,
            tried: BTreeMap::new(),
            form: None,
            deleting: None,
            told: None,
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
            let notes = read.map_err(|error| error.text())?;
            let settings = SettingsFile::in_folder(&data_folder).read();
            let settings = settings.map_err(|error| error.text())?;
            Ok::<_, String>(ReadNotes {
                repositories: find_repositories(&settings.repositories, &notes),
                notes,
                most_found: settings.notes.most_found,
            })
        });
        cx.spawn(async move |list, cx| {
            let changed = changing.await;
            let _ = list.update(cx, |list, cx| {
                match changed {
                    Ok(read) => {
                        (list.read, list.problem) = (Some(read), None);
                        list.try_proposed(cx);
                        finish(list, cx);
                    }
                    Err(problem) => {
                        list.problem = Some(problem.into());
                        if let Some(open) = &mut list.form {
                            open.is_saving = false;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Those that the user looks at.
    fn shown(&self) -> impl Iterator<Item = &Note> {
        let notes = self.read.iter().flat_map(|read| &read.notes);
        notes.filter(|note| self.filter.fits(note))
    }

    fn choose_filter(&mut self, filter: NoteFilter, cx: &mut Context<Self>) {
        self.filter = filter;
        (self.deleting, self.told) = (None, None);
        cx.notify();
    }

    /// One that is for all repositories has no code to try it on.
    fn try_proposed(&mut self, cx: &mut Context<Self>) {
        let Some(read) = &self.read else {
            return;
        };
        let most = read.most_found;
        for note in &read.notes {
            let (ProposedPattern::Waiting(pattern), Some(folder)) =
                (&note.proposed_pattern, &note.repository)
            else {
                continue;
            };
            let id = note.id;
            let earlier = self.tried.get(&id);
            if earlier.is_some_and(|tried| tried.pattern == *pattern) {
                continue;
            }
            let tried = TriedPattern {
                pattern: pattern.clone(),
                result: None,
            };
            self.tried.insert(id, tried);
            let (pattern, root) = (pattern.clone(), PathBuf::from(folder));
            cx.spawn(async move |list, cx| {
                let looked_for = pattern.clone();
                let trying = run_in_background(cx, move || {
                    try_pattern(&looked_for, &root, &Version::Worktree, None, most)
                });
                let result = trying.await.map_err(|error| error.text().into());
                let _ = list.update(cx, |list, cx| {
                    let tried = list.tried.get_mut(&id);
                    if let Some(tried) = tried.filter(|tried| tried.pattern == pattern) {
                        tried.result = Some(result);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn change_note(&mut self, note: &Note, window: &mut Window, cx: &mut Context<Self>) {
        let written = NewNote {
            text: note.text.clone(),
            pattern: note.pattern.clone(),
            repository: note.repository.clone(),
        };
        self.open_form(Some(note.id), written, window, cx);
    }

    /// For the repository that the user looks at, or else for all.
    fn start_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let repository = match &self.filter {
            NoteFilter::Repository(folder) => Some(folder.clone()),
            NoteFilter::All | NoteFilter::Global => None,
        };
        let empty = NewNote {
            text: String::new(),
            pattern: WrittenPattern::default(),
            repository,
        };
        self.open_form(None, empty, window, cx);
    }

    fn open_form(
        &mut self,
        id: Option<i64>,
        written: NewNote,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.form.as_ref();
        if open.is_some_and(|open| open.form.read(cx).is_changed(cx)) {
            self.problem = Some(t!("notes.finish_first").to_string().into());
            cx.notify();
            return;
        }
        let Some(read) = &self.read else {
            return;
        };
        let (repositories, most) = (read.repositories.clone(), read.most_found);
        let form = cx.new(|cx| {
            let mut form = NoteForm::new(written, FirstField::Text, window, cx);
            form.tell(t!("notes.pattern_hint").to_string(), cx);
            form.offer_repositories(repositories, most, cx);
            form
        });
        let events = cx.subscribe(&form, move |list, _, event, cx| match event {
            FormEvent::Saved(note) => list.save(id, note.clone(), cx),
            FormEvent::Closed => {
                list.form = None;
                cx.notify();
            }
        });
        (self.deleting, self.told) = (None, None);
        self.form = Some(OpenForm {
            note: id,
            form,
            is_saving: false,
            _events: events,
        });
        cx.notify();
    }

    /// What the user typed stays when it can't be saved.
    fn save(&mut self, id: Option<i64>, note: NewNote, cx: &mut Context<Self>) {
        let Some(open) = self.form.as_mut().filter(|open| !open.is_saving) else {
            return;
        };
        open.is_saving = true;
        self.change(
            move |store| match id {
                Some(id) => store.edit(id, &note),
                None => store.add_all(&[note]),
            },
            |list, _| list.form = None,
            cx,
        );
    }

    fn accept_pattern(&mut self, note: &Note, pattern: &WrittenPattern, cx: &mut Context<Self>) {
        let (id, note) = (
            note.id,
            NewNote {
                text: note.text.clone(),
                pattern: pattern.clone(),
                repository: note.repository.clone(),
            },
        );
        self.change(move |store| store.edit(id, &note), |_, _| {}, cx);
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

    /// The question whether it can go takes the place of the menu.
    fn show_note_menu(&self, note: &Note, cx: &Context<Self>) -> AnyElement {
        let (id, number, note) = (note.id, note.id as usize, note.clone());
        if self.deleting == Some(id) {
            let delete = show_delete(("delete note", number).into(), true);
            let delete = delete.on_click(cx.listener(move |list, _, _, cx| list.delete(id, cx)));
            return delete.into_any_element();
        }
        let list = cx.entity();
        show_more(("more for note", number))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let note = note.clone();
                let change = menu_item(t!("notes.change"), &list, move |list, window, cx| {
                    list.change_note(&note, window, cx);
                });
                let delete = menu_item(t!("notes.delete"), &list, move |list, _, cx| {
                    list.delete(id, cx);
                });
                menu.item(change).item(delete)
            })
            .into_any_element()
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
        let open = self.form.as_ref().filter(|open| open.note == Some(note.id));
        if let Some(open) = open {
            return card.child(open.form.clone());
        }
        let work = self.show_note_menu(note, cx);
        let files = if note.pattern.files.is_empty() {
            t!("notes.all_files").to_string()
        } else {
            note.pattern.files.clone()
        };
        let repository = text_for_repository(note.repository.as_deref());
        let fine = (note.fine_count > 0)
            .then(|| t!("notes.fine_count", count = note.fine_count).to_string());
        let details = [
            Some(repository),
            note.pattern.has_code().then_some(files),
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
            .children(note.pattern.has_code().then(|| {
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .font_family(theme.mono_font_family.clone())
                    .child(note.pattern.code.clone())
            }))
            .children(self.show_without_pattern(note, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_4()
                    .text_color(theme.muted_foreground)
                    .children(details),
            );
        let work = div().flex().flex_none().child(work);
        card.child(div().flex().gap_4().child(texts).child(work))
    }
}

/// The folders of the repositories of these worktrees, and of those with a note.
fn find_repositories(worktrees: &[PathBuf], notes: &[Note]) -> Vec<String> {
    // The inbox tells which ones can't be read.
    let found = worktrees
        .iter()
        .filter_map(|root| find_repository(root).ok());
    let found = found.map(|folder| folder.to_string_lossy().into_owned());
    let noted = notes.iter().filter_map(|note| note.repository.clone());
    let all: BTreeSet<String> = found.chain(noted).collect();
    let mut all: Vec<String> = all.into_iter().collect();
    all.sort_by_key(|folder| name_of_repository(folder).to_lowercase());
    all
}

/// Null is for all of them.
pub(super) fn text_for_repository(folder: Option<&str>) -> String {
    folder.map_or_else(
        || t!("notes.all_repositories").to_string(),
        |folder| name_of_repository(folder).to_owned(),
    )
}

impl NoteList {
    /// What an agent proposes. Null for a note with a pattern.
    fn show_without_pattern(&self, note: &Note, cx: &Context<Self>) -> Option<Div> {
        if note.pattern.has_code() {
            return None;
        }
        let quiet = cx.theme().muted_foreground;
        let ProposedPattern::Waiting(pattern) = &note.proposed_pattern else {
            let text = if note.proposed_pattern == ProposedPattern::Declined {
                t!("notes.without_pattern")
            } else {
                t!("notes.waits_for_pattern")
            };
            return Some(div().text_color(quiet).child(text.to_string()));
        };
        let (id, number) = (note.id, note.id as usize);
        let tried = self.tried.get(&id).and_then(|tried| tried.result.as_ref());
        let (accepted, by_agent) = (note.clone(), pattern.clone());
        let accept = Button::new(("accept pattern", number))
            .primary()
            .small()
            .label(t!("notes.accept_pattern").to_string())
            .on_click(cx.listener(move |list, _, _, cx| {
                list.accept_pattern(&accepted, &by_agent, cx);
            }));
        let decline = Button::new(("decline pattern", number))
            .ghost()
            .small()
            .label(t!("notes.decline_pattern").to_string())
            .on_click(cx.listener(move |list, _, _, cx| {
                list.change(move |store| store.decline_pattern(id), |_, _| {}, cx);
            }));
        let code = div()
            .text_xs()
            .text_color(quiet)
            .font_family(cx.theme().mono_font_family.clone())
            .child(format!("{} {}", pattern.code, pattern.files));
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(t!("notes.proposed_pattern").to_string())
                .children(tried.map(|tried| show_tried(tried, cx)))
                .child(code)
                .child(div().flex().gap_2().child(accept).child(decline)),
        )
    }

    fn show_filter(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let read = self.read.as_ref();
        let repositories = read.map(|read| read.repositories.clone());
        let repositories = repositories.into_iter().flatten();
        let filters = [NoteFilter::All, NoteFilter::Global]
            .into_iter()
            .chain(repositories.map(NoteFilter::Repository));
        let choices = filters.map(|filter| {
            let name = match &filter {
                NoteFilter::All => t!("notes.all").to_string(),
                NoteFilter::Global => t!("notes.global").to_string(),
                NoteFilter::Repository(folder) => text_for_repository(Some(folder)),
            };
            let notes = read.iter().flat_map(|read| &read.notes);
            let count = notes.filter(|note| filter.fits(note)).count();
            (format!("{name} · {count}"), filter)
        });
        let choices = choices.collect();
        show_choice(
            "note filter",
            choices,
            &self.filter,
            Self::choose_filter,
            cx,
        )
    }

    fn show_tools(&self, cx: &Context<Self>) -> Div {
        let add = Button::new("add note")
            .primary()
            .small()
            .label(t!("notes.add").to_string())
            .on_click(cx.listener(|list, _, window, cx| list.start_new(window, cx)));
        let (list, has_notes) = (cx.weak_entity(), self.shown().next().is_some());
        let more = t!("notes.more").to_string();
        let more = Button::new("more for notes")
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .tooltip(more.clone())
            .accessibility_label(more)
            .dropdown_menu(move |menu, _, _| {
                let (importing, exporting) = (list.clone(), list.clone());
                let import = PopupMenuItem::new(t!("notes.import").to_string());
                let export = PopupMenuItem::new(t!("notes.export_shown").to_string());
                // The list can be gone by now.
                menu.item(import.on_click(move |_, _, cx| {
                    let _ = importing.update(cx, |list, cx| list.choose_import(cx));
                }))
                .item(export.disabled(!has_notes).on_click(move |_, _, cx| {
                    let _ = exporting.update(cx, |list, cx| list.export(cx));
                }))
            });
        // Its form has the main button then.
        let is_adding = self.form.as_ref().is_some_and(|open| open.note.is_none());
        let tools = div().flex().flex_wrap().items_center().gap_2();
        tools
            .child(self.show_filter(cx))
            .child(div().flex_1())
            .child(more)
            .children((!is_adding).then_some(add))
    }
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
        let told = self.told.clone();
        let told = told.map(|text| div().text_color(cx.theme().success).child(text));
        let notes = self.read.as_ref().map(|read| &read.notes);
        let hint = match notes {
            Some(notes) if notes.is_empty() => t!("notes.nothing"),
            Some(_) if self.shown().next().is_none() => t!("notes.nothing_here"),
            _ => t!("notes.list_hint"),
        };
        let hint = div()
            .whitespace_normal()
            .text_color(cx.theme().muted_foreground)
            .child(hint.to_string());
        let rows: Vec<Div> = self.shown().map(|note| self.show_note(note, cx)).collect();
        let new = self.form.as_ref().filter(|open| open.note.is_none());
        let new = new.map(|open| show_card(div().child(open.form.clone()), cx).mx_0());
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
                    .children(told)
                    .child(hint)
                    .child(self.show_tools(cx))
                    .children(self.show_import(cx))
                    .children(new)
                    .child(div().flex().flex_col().children(rows)),
            )
    }
}
