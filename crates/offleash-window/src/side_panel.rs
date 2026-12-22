use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, rems, uniform_list,
};
use offleash_core::comments::Comment;
use offleash_core::files::{TreeRow, list_files, search_files, show_tree};
use offleash_core::reviewed::ReviewState;
use rust_i18n::t;

use crate::comments::{CommentChange, show_answer, text_for_status};

/// Deeper steps don't move further to the right, or their names would not fit.
const DEEPEST_INDENT: usize = 6;
const INDENT_REMS: f32 = 0.75;
/// How many things can be done with a comment, to give each button its own number.
const CHANGES: usize = 3;

/// The steps to review, the changed files, and all files of the repository.
pub struct SidePanel {
    root: PathBuf,
    view: View,
    /// In the order to review them.
    parts: Vec<ListedPart>,
    shown_part: Option<usize>,
    changes: Vec<ListedChange>,
    comments: Vec<Comment>,
    /// Empty until the reader asks for them.
    files: Vec<String>,
    open_folders: HashSet<String>,
    /// Made on the first draw, because it needs the window.
    search: Option<Entity<InputState>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Flow,
    Changes,
    AllFiles,
    Comments,
}

const VIEWS: [View; 4] = [View::Flow, View::Changes, View::AllFiles, View::Comments];

#[derive(Debug, Clone)]
pub struct ListedChange {
    pub path: SharedString,
    pub added: usize,
    pub removed: usize,
    pub state: ReviewState,
    pub is_generated: bool,
}

/// A step in the flow, or a file without a place in it.
#[derive(Debug, Clone)]
pub struct ListedPart {
    pub title: SharedString,
    /// Its file for a step, or its folder for a file.
    pub place: SharedString,
    pub depth: usize,
    pub is_step: bool,
    pub state: ReviewState,
}

pub enum PanelEvent {
    CommentChosen(i64),
    CommentChanged(i64, CommentChange),
    PartChosen(usize),
    PartReviewToggled(usize),
    ChangeChosen(SharedString),
    FileChosen(SharedString),
    ReviewToggled(SharedString),
}

impl EventEmitter<PanelEvent> for SidePanel {}

/// One row in the flow.
enum PartRow {
    RestHeading,
    Part(usize, ListedPart),
}

/// One line in the list of changes.
enum ChangeRow {
    GeneratedHeading,
    Change(ListedChange),
}

impl SidePanel {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            view: View::Flow,
            parts: Vec::new(),
            shown_part: None,
            changes: Vec::new(),
            comments: Vec::new(),
            files: Vec::new(),
            open_folders: HashSet::new(),
            search: None,
        }
    }

    pub fn show_changes(&mut self, changes: Vec<ListedChange>, cx: &mut Context<Self>) {
        self.changes = changes;
        if self.view == View::AllFiles {
            self.read_files(cx);
        }
        cx.notify();
    }

    pub fn show_parts(
        &mut self,
        parts: Vec<ListedPart>,
        shown_part: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.parts = parts;
        self.shown_part = shown_part;
        cx.notify();
    }

    pub fn show_comments(&mut self, comments: Vec<Comment>, cx: &mut Context<Self>) {
        self.comments = comments;
        cx.notify();
    }

    fn choose_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        if view == View::AllFiles {
            self.read_files(cx);
        }
        cx.notify();
    }

    fn read_files(&self, cx: &Context<Self>) {
        let root = self.root.clone();
        cx.spawn(async move |panel, cx| {
            let files = cx.background_spawn(async move { list_files(&root) }).await;
            // When git fails, such as for a deleted worktree, the last list stays.
            if let Ok(files) = files {
                let _ = panel.update(cx, |panel, cx| {
                    panel.files = files;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn toggle_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.open_folders.remove(path) {
            self.open_folders.insert(path.to_owned());
        }
        cx.notify();
    }

    fn search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(search) = &self.search {
            return search.clone();
        }
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("panel.search").to_string()));
        cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        self.search = Some(search.clone());
        search
    }

    fn show_flow(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let rows = part_rows(&self.parts, search);
        if rows.is_empty() {
            return show_nothing_found(cx);
        }
        let shown_part = self.shown_part;
        uniform_list(
            "flow",
            rows.len(),
            cx.processor(move |_, range: Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .map(|row| match row {
                        PartRow::RestHeading => show_rest_heading(cx),
                        PartRow::Part(number, part) => {
                            show_part(*number, part, shown_part == Some(*number), cx)
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full()
        .into_any_element()
    }

    fn show_comment_list(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let search = search.to_lowercase();
        // The latest first, and what the user closed last.
        let (closed, open): (Vec<&Comment>, Vec<&Comment>) = self
            .comments
            .iter()
            .rev()
            .filter(|comment| {
                let answer = comment.answer.as_deref().unwrap_or_default();
                let text = format!("{} {} {answer}", comment.place.path, comment.text);
                text.to_lowercase().contains(&search)
            })
            .partition(|comment| comment.is_closed);
        if open.is_empty() && closed.is_empty() {
            return show_quiet_text(t!("panel.no_comments").to_string(), cx);
        }
        let heading = (!closed.is_empty())
            .then(|| show_quiet_text(t!("panel.closed_comments").to_string(), cx));
        div()
            .id("comments")
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .p_1()
            .overflow_y_scroll()
            .children(open.into_iter().map(|comment| show_comment(comment, cx)))
            .children(heading)
            .children(closed.into_iter().map(|comment| show_comment(comment, cx)))
            .into_any_element()
    }

    fn show_change_list(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let rows = change_rows(&self.changes, search);
        if rows.is_empty() {
            return show_nothing_found(cx);
        }
        uniform_list(
            "changes",
            rows.len(),
            cx.processor(move |_, range: Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .map(|row| match row {
                        ChangeRow::GeneratedHeading => show_heading(cx),
                        ChangeRow::Change(change) => show_change(change, cx),
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full()
        .into_any_element()
    }

    fn show_all_files(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let rows = if search.is_empty() {
            show_tree(&self.files, &self.open_folders)
        } else {
            search_files(&self.files, search)
        };
        if rows.is_empty() {
            return show_nothing_found(cx);
        }
        let changed: HashSet<SharedString> = self
            .changes
            .iter()
            .map(|change| change.path.clone())
            .collect();
        uniform_list(
            "files",
            rows.len(),
            cx.processor(move |_, range: Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .map(|row| show_file(row, changed.contains(row.path.as_str()), cx))
                    .collect::<Vec<_>>()
            }),
        )
        .size_full()
        .into_any_element()
    }
}

impl Render for SidePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search = self.search_input(window, cx);
        let searched = search.read(cx).value().trim().to_owned();
        let to_review = || self.changes.iter().filter(|change| !change.is_generated);
        let reviewed = to_review()
            .filter(|change| change.state == ReviewState::Reviewed)
            .count();
        let changes = t!(
            "panel.changes",
            reviewed = reviewed,
            count = to_review().count()
        );
        let reviewed_parts = self
            .parts
            .iter()
            .filter(|part| part.state == ReviewState::Reviewed)
            .count();
        let flow = t!(
            "panel.flow",
            reviewed = reviewed_parts,
            count = self.parts.len()
        );
        let open_comments = self.comments.iter().filter(|one| !one.is_closed).count();
        let comments = t!("panel.comments", count = open_comments);
        let tabs = TabBar::new("views")
            .small()
            .selected_index(
                VIEWS
                    .iter()
                    .position(|view| *view == self.view)
                    .unwrap_or(0),
            )
            .child(Tab::new().label(flow.to_string()))
            .child(Tab::new().label(changes.to_string()))
            .child(Tab::new().label(t!("panel.all_files").to_string()))
            .child(Tab::new().label(comments.to_string()))
            .on_click(cx.listener(|panel, index: &usize, _, cx| {
                panel.choose_view(VIEWS[*index], cx);
            }));
        let list = match self.view {
            View::Flow => self.show_flow(&searched, cx),
            View::Changes => self.show_change_list(&searched, cx),
            View::AllFiles => self.show_all_files(&searched, cx),
            View::Comments => self.show_comment_list(&searched, cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().sidebar)
            .child(tabs)
            .child(
                div()
                    .flex_none()
                    .p_2()
                    .child(Input::new(&search).small().cleanable(true)),
            )
            .child(div().flex_1().min_h_0().px_1().pb_1().child(list))
    }
}

fn part_rows(parts: &[ListedPart], search: &str) -> Vec<PartRow> {
    let search = search.to_lowercase();
    let is_found = |part: &ListedPart| {
        let text = format!("{} {}", part.title, part.place).to_lowercase();
        search.split_whitespace().all(|word| text.contains(word))
    };
    let mut rows = Vec::new();
    let mut has_heading = false;
    // Files without a place in the flow are last already.
    for (number, part) in parts.iter().enumerate().filter(|(_, part)| is_found(part)) {
        if !part.is_step && !has_heading {
            rows.push(PartRow::RestHeading);
            has_heading = true;
        }
        rows.push(PartRow::Part(number, part.clone()));
    }
    rows
}

fn show_part(
    number: usize,
    part: &ListedPart,
    is_shown: bool,
    cx: &Context<SidePanel>,
) -> AnyElement {
    let quiet = cx.theme().muted_foreground;
    let warning = cx.theme().warning;
    let is_reviewed = part.state == ReviewState::Reviewed;
    let title_color = if is_reviewed {
        quiet
    } else {
        cx.theme().foreground
    };
    let mark = |text: String| div().flex_none().text_color(warning).child(text);
    let changed_again = (part.state == ReviewState::ChangedSince)
        .then(|| mark(t!("panel.changed_since").to_string()));
    let text = div()
        .flex()
        .flex_col()
        .w_full()
        .child(
            div()
                .w_full()
                .truncate()
                .text_color(title_color)
                .child(part.title.clone()),
        )
        .child(
            div()
                .flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(quiet)
                        .child(part.place.clone()),
                )
                .children(changed_again),
        );
    let checkbox = Checkbox::new(("part reviewed", number))
        .small()
        .checked(is_reviewed)
        .accessibility_label(t!("review.reviewed").to_string())
        .on_change(cx.listener(move |_, _: &bool, _, cx| {
            cx.emit(PanelEvent::PartReviewToggled(number));
        }));
    let row = Button::new(("part", number))
        .ghost()
        .flex_1()
        .min_w_0()
        .h_10()
        .overflow_hidden()
        .accessibility_label(part.title.clone())
        .child(text)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(PanelEvent::PartChosen(number))));
    div()
        .flex()
        .w_full()
        .h_11()
        .items_center()
        .pl_1()
        .rounded(cx.theme().radius)
        .when(is_shown, |row| row.bg(cx.theme().list_active))
        .child(checkbox)
        .children(show_depth(part.depth.min(DEEPEST_INDENT), cx))
        .child(row)
        .into_any_element()
}

fn show_comment(comment: &Comment, cx: &Context<SidePanel>) -> AnyElement {
    let id = comment.id;
    let number = id as usize;
    let quiet = cx.theme().muted_foreground;
    let (_, file) = comment
        .place
        .path
        .rsplit_once('/')
        .unwrap_or(("", &comment.place.path));
    let place = Button::new(("comment place", number))
        .link()
        .small()
        .label(format!("{file}:{}", comment.place.line))
        .tooltip(comment.place.path.clone())
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(PanelEvent::CommentChosen(id))));
    let button = |change: CommentChange, text: String| {
        Button::new(("comment change", number * CHANGES + change as usize))
            .ghost()
            .small()
            .label(text)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(PanelEvent::CommentChanged(id, change));
            }))
    };
    let buttons = if comment.is_closed {
        vec![button(
            CommentChange::UndoClose,
            t!("comment.undo").to_string(),
        )]
    } else {
        let reopen = (comment.handled_at.is_some())
            .then(|| button(CommentChange::Reopen, t!("comment.reopen").to_string()));
        let close = button(CommentChange::Close, t!("comment.close").to_string());
        reopen.into_iter().chain([close]).collect()
    };
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap_1()
        .p_2()
        .rounded(cx.theme().radius_lg)
        .bg(cx.theme().muted)
        .when(comment.is_closed, |card| card.text_color(quiet))
        .child(div().flex().child(place))
        .child(comment.text.clone())
        .children(comment.answer.clone().map(|answer| show_answer(answer, cx)))
        .child(
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(quiet)
                        .child(text_for_status(comment)),
                )
                .children(buttons),
        )
        .into_any_element()
}

fn show_rest_heading(cx: &Context<SidePanel>) -> AnyElement {
    div()
        .flex()
        .h_11()
        .items_end()
        .pb_1()
        .child(show_quiet_text(t!("flow.rest").to_string(), cx))
        .into_any_element()
}

fn change_rows(changes: &[ListedChange], search: &str) -> Vec<ChangeRow> {
    let search = search.to_lowercase();
    let is_found = |change: &&ListedChange| {
        let path = change.path.to_lowercase();
        search.split_whitespace().all(|word| path.contains(word))
    };
    let mut rows = Vec::new();
    let mut has_heading = false;
    // Generated files are last already.
    for change in changes.iter().filter(is_found) {
        if change.is_generated && !has_heading {
            rows.push(ChangeRow::GeneratedHeading);
            has_heading = true;
        }
        rows.push(ChangeRow::Change(change.clone()));
    }
    rows
}

fn show_change(change: &ListedChange, cx: &Context<SidePanel>) -> AnyElement {
    let path = change.path.clone();
    let quiet = cx.theme().muted_foreground;
    let is_reviewed = change.state == ReviewState::Reviewed;
    let name_color = if is_reviewed {
        quiet
    } else {
        cx.theme().foreground
    };
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", &path));
    let changed_again = (change.state == ReviewState::ChangedSince).then(|| {
        div()
            .flex_none()
            .text_color(cx.theme().warning)
            .child(t!("panel.changed_since").to_string())
    });
    let count = |color, text| div().flex_none().text_color(color).child(text);
    let text = div()
        .flex()
        .w_full()
        .gap_2()
        .child(
            div()
                .flex_none()
                .text_color(name_color)
                .child(name.to_owned()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(quiet)
                .child(folder.to_owned()),
        )
        .children(changed_again)
        .child(count(cx.theme().success, format!("+{}", change.added)))
        .child(count(cx.theme().danger, format!("−{}", change.removed)));

    let toggled_path = path.clone();
    let mark = Checkbox::new(SharedString::from(format!("reviewed {path}")))
        .small()
        .checked(is_reviewed)
        .accessibility_label(t!("review.reviewed").to_string())
        .on_change(cx.listener(move |_, _: &bool, _, cx| {
            cx.emit(PanelEvent::ReviewToggled(toggled_path.clone()));
        }));
    let chosen_path = path.clone();
    let row = Button::new(path.clone())
        .ghost()
        .small()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .accessibility_label(path)
        .child(text)
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(PanelEvent::ChangeChosen(chosen_path.clone()));
        }));
    div()
        .flex()
        .w_full()
        .items_center()
        .pl_1()
        .child(mark)
        .child(row)
        .into_any_element()
}

fn show_file(row: &TreeRow, is_changed: bool, cx: &Context<SidePanel>) -> AnyElement {
    let path = SharedString::from(row.path.clone());
    let color = if is_changed {
        cx.theme().link
    } else {
        cx.theme().foreground
    };
    let arrow = row.is_open.map(|is_open| {
        let name = if is_open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        Icon::new(name).xsmall()
    });
    let text = div()
        .flex()
        .w_full()
        .items_center()
        .gap_1()
        .text_color(color)
        .child(div().w_4().flex_none().children(arrow))
        .child(div().flex_1().min_w_0().truncate().child(row.name.clone()));
    let is_folder = row.is_open.is_some();
    let chosen_path = path.clone();
    let button = Button::new(path.clone())
        .ghost()
        .small()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .accessibility_label(path)
        .child(text)
        .on_click(cx.listener(move |panel, _, _, cx| {
            if is_folder {
                panel.toggle_folder(&chosen_path, cx);
            } else {
                cx.emit(PanelEvent::FileChosen(chosen_path.clone()));
            }
        }));
    div()
        .flex()
        .w_full()
        .children(show_depth(row.depth, cx))
        .child(button)
        .into_any_element()
}

/// One vertical line for each level above a row, so rows of the same level are easy to tell apart.
fn show_depth(depth: usize, cx: &Context<SidePanel>) -> impl Iterator<Item = Div> {
    let color = cx.theme().input;
    (0..depth).map(move |_| {
        div()
            .flex_none()
            .w(rems(INDENT_REMS))
            .self_stretch()
            .ml(rems(INDENT_REMS / 2.))
            .border_l_1()
            .border_color(color)
    })
}

fn show_heading(cx: &Context<SidePanel>) -> AnyElement {
    show_quiet_text(t!("panel.generated").to_string(), cx)
}

fn show_nothing_found(cx: &Context<SidePanel>) -> AnyElement {
    show_quiet_text(t!("panel.not_found").to_string(), cx)
}

fn show_quiet_text(text: String, cx: &Context<SidePanel>) -> AnyElement {
    div()
        .px_2()
        .child(Label::new(text).text_color(cx.theme().muted_foreground))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_files_get_one_heading_and_only_when_found() {
        let changes = [
            listed("src/Page.java", false),
            listed("Cargo.lock", true),
            listed("web/yarn.lock", true),
        ];

        assert_eq!(
            shown(&changes, ""),
            ["src/Page.java", "-", "Cargo.lock", "web/yarn.lock"]
        );
        assert_eq!(shown(&changes, "PAGE src"), ["src/Page.java"]);
        assert_eq!(shown(&changes, "web"), ["-", "web/yarn.lock"]);
    }

    #[test]
    fn files_outside_the_flow_get_one_heading_and_keep_their_number() {
        let parts = [
            part("Page.save", true),
            part("README.md", false),
            part("notes.md", false),
        ];
        let shown = |search: &str| -> Vec<String> {
            part_rows(&parts, search)
                .iter()
                .map(|row| match row {
                    PartRow::RestHeading => "-".to_owned(),
                    PartRow::Part(number, part) => format!("{number} {}", part.title),
                })
                .collect()
        };

        assert_eq!(shown(""), ["0 Page.save", "-", "1 README.md", "2 notes.md"]);
        assert_eq!(shown("NOTES"), ["-", "2 notes.md"]);
        assert_eq!(shown("save"), ["0 Page.save"]);
    }

    fn part(title: &'static str, is_step: bool) -> ListedPart {
        ListedPart {
            title: title.into(),
            place: "".into(),
            depth: 0,
            is_step,
            state: ReviewState::ToReview,
        }
    }

    fn shown(changes: &[ListedChange], search: &str) -> Vec<String> {
        change_rows(changes, search)
            .iter()
            .map(|row| match row {
                ChangeRow::GeneratedHeading => "-".to_owned(),
                ChangeRow::Change(change) => change.path.to_string(),
            })
            .collect()
    }

    fn listed(path: &'static str, is_generated: bool) -> ListedChange {
        ListedChange {
            path: path.into(),
            added: 1,
            removed: 0,
            state: ReviewState::ToReview,
            is_generated,
        }
    }
}
