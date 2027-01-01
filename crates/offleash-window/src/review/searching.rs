//! Searches all changes, or the code a link opened.

use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{DiffFile, DiffLinePosition, DiffSpanHighlight, DiffState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, Focusable as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, div, rems,
};
use offleash_core::look::Source;
use offleash_core::search::SearchedText;
use rust_i18n::t;

use crate::jump::Step;
use crate::jump::jump_to_line;
use crate::peek::{PeekContent, ReadCode};
use crate::review::groups::Page;
use crate::review::loaded::LoadedReview;
use crate::review::stepping::TopOfScreen;

const FIELD_WIDTH_REMS: f32 = 20.;

pub(super) struct Search {
    input: Entity<InputState>,
    /// In the code a link opened, for as long as that is there. Otherwise in all changes.
    is_in_opened_code: bool,
    /// Enter shows a list of all files, instead of going to the next place in the changes.
    is_in_all_files: bool,
    hits: Vec<Hit>,
    /// There are more hits than the settings allow.
    has_more: bool,
    /// Null until the reader goes to one.
    current: Option<usize>,
    /// What the hits were found in. Null before the first search.
    searched: Option<SearchedCode>,
    _typing: Subscription,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Hit {
    /// The number of the file, in the order they are searched.
    file: usize,
    /// Null when it is on the page already.
    group: Option<usize>,
    line: DiffLinePosition,
    columns: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SearchedCode {
    text: SharedString,
    code: CodeToSearch,
    version: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodeToSearch {
    /// What a link opened.
    Opened(EntityId),
    /// In the order they are listed.
    ShownPage(EntityId),
    /// In the order to review them.
    Groups,
}

struct SearchedFile {
    group: Option<usize>,
    file: DiffFile,
}

impl LoadedReview {
    /// Opens the search, or goes back to it.
    pub(super) fn open_search(
        &mut self,
        is_in_all_files: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opened_code = self.opened_code().cloned();
        let is_in_opened_code = opened_code
            .as_ref()
            .is_some_and(|code| code.focus_handle(cx).contains_focused(window, cx));
        let selected = opened_code
            .as_ref()
            .filter(|_| is_in_opened_code)
            .or_else(|| self.live.shown_diff())
            .map(|code| code.read(cx).selected_text(cx))
            .filter(|text| !text.is_empty() && !text.contains('\n'));

        let input = match &mut self.search {
            Some(search) => {
                search.is_in_opened_code = is_in_opened_code;
                search.is_in_all_files = is_in_all_files;
                search.input.clone()
            }
            None => {
                let input = cx.new(|cx| InputState::new(window, cx));
                let typing = cx.subscribe_in(&input, window, |review, _, event, window, cx| {
                    if let InputEvent::PressEnter { shift, .. } = event {
                        let mut search = review.search.iter();
                        if search.any(|search| search.is_in_all_files) {
                            review.search_all_files(cx);
                            return;
                        }
                        let step = if *shift { Step::Previous } else { Step::Next };
                        review.go_to_hit(step, window, cx);
                    }
                    cx.notify();
                });
                self.search = Some(Search {
                    input: input.clone(),
                    is_in_opened_code,
                    is_in_all_files,
                    hits: Vec::new(),
                    has_more: false,
                    current: None,
                    searched: None,
                    _typing: typing,
                });
                input
            }
        };
        let repository = self.side_panel.read(cx).name_of(&self.live.listed);
        let placeholder = match repository {
            _ if is_in_opened_code && !is_in_all_files => t!("search.in_opened_code"),
            Some(name) if is_in_all_files => t!("search.placeholder_all_files_in", name = name),
            Some(name) => t!("search.placeholder_in", name = name),
            None if is_in_all_files => t!("search.placeholder_all_files"),
            None => t!("search.placeholder"),
        };
        input.update(cx, |input, cx| {
            input.set_placeholder(placeholder.to_string(), window, cx);
            if let Some(selected) = selected {
                input.set_value(selected, window, cx);
            }
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    /// Shows a list of the lines below the changes.
    pub(super) fn search_all_files(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &self.search else {
            return;
        };
        let text = search.input.read(cx).value();
        if text.is_empty() {
            return;
        }
        let most = self.live.settings.most_lines_found;
        let read = move |source: &Source| ReadCode::search(source, &text, most);
        self.read_and_open(read, 0, None, cx);
    }

    pub(super) fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search = None;
        self.wants_focus_on_code = true;
        cx.notify();
    }

    pub(super) fn is_typing_search(&self, window: &Window, cx: &App) -> bool {
        let search = self.search.as_ref();
        search.is_some_and(|search| search.input.focus_handle(cx).contains_focused(window, cx))
    }

    fn opened_code(&self) -> Option<&Entity<DiffState>> {
        match &self.peek.as_ref()?.content {
            PeekContent::File(code) => Some(code),
            PeekContent::Message(_) | PeekContent::Choice(..) | PeekContent::Commits(_) => None,
        }
    }

    fn code_to_search(&self, is_in_opened_code: bool) -> CodeToSearch {
        if let Some(opened) = self.opened_code().filter(|_| is_in_opened_code) {
            return CodeToSearch::Opened(opened.entity_id());
        }
        let is_one_page = matches!(self.live.page, Page::AllChanges | Page::SinceComments(_));
        match self.live.shown_diff().filter(|_| is_one_page) {
            Some(diff) => CodeToSearch::ShownPage(diff.entity_id()),
            None => CodeToSearch::Groups,
        }
    }

    /// Where the hits of the page that is shown are.
    fn searched_diff(&self, code: CodeToSearch) -> Option<&Entity<DiffState>> {
        match code {
            CodeToSearch::Opened(_) => self.opened_code(),
            CodeToSearch::ShownPage(_) | CodeToSearch::Groups => self.live.shown_diff(),
        }
    }

    fn files_to_search(&self, code: CodeToSearch, cx: &App) -> Vec<SearchedFile> {
        let live = &self.live;
        if code == CodeToSearch::Groups {
            let groups = live.groups.iter().enumerate();
            let files = groups.flat_map(|(number, group)| {
                let files = live.files_of(group).into_iter();
                files.map(move |file| (Some(number), file))
            });
            return files
                .map(|(group, file)| SearchedFile { group, file })
                .collect();
        }
        let files = self
            .searched_diff(code)
            .map(|diff| diff.read(cx).files().to_vec());
        let files = files.into_iter().flatten();
        files
            .map(|file| SearchedFile { group: None, file })
            .collect()
    }

    /// Searches again when the text or the code is different now.
    pub(super) fn update_search(&mut self, cx: &App) {
        let Some(search) = &self.search else {
            return;
        };
        let live = &self.live;
        let code = self.code_to_search(search.is_in_opened_code);
        let text = search.input.read(cx).value();
        let searched = Some(SearchedCode {
            text: text.clone(),
            code,
            version: live.code_version.get(),
        });
        if search.searched == searched {
            return;
        }
        let is_same_text = search.searched.as_ref().map(|before| &before.text) == Some(&text);
        let most = live.settings.most_search_hits;
        let mut hits = match SearchedText::new(&text) {
            Some(text) => find_hits(&self.files_to_search(code, cx), &text, most + 1),
            None => Vec::new(),
        };
        let has_more = hits.len() > most;
        hits.truncate(most);
        if let Some(search) = &mut self.search {
            let before = search.current.map(|current| search.hits[current].clone());
            search.current = before
                .filter(|_| is_same_text)
                .and_then(|before| hits.iter().position(|hit| *hit == before));
            search.hits = hits;
            search.has_more = has_more;
            search.searched = searched;
        }
    }

    pub(super) fn go_to_hit(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            self.open_search(false, window, cx);
            return;
        }
        self.update_search(cx);
        let Some(search) = &self.search else {
            return;
        };
        let code = self.code_to_search(search.is_in_opened_code);
        let shown_group = self.shown_group();
        // After going to another group, the search goes on from there.
        let current = search.current.filter(|&current| {
            let group = search.hits[current].group;
            group.is_none() || group == shown_group
        });
        let top = self.top_of_searched(code, cx);
        let Some(next) = find_next(&search.hits, current, top, step) else {
            return;
        };
        let Hit { group, line, .. } = search.hits[next].clone();
        if let Some(group) = group.filter(|_| group != shown_group) {
            self.show_group(group, cx);
            if self.is_typing_search(window, cx) {
                self.wants_focus_on_code = false;
            }
        }
        let lines_above = self.live.settings.lines_above_edit;
        if let Some(diff) = self.searched_diff(code) {
            let diff = diff.clone();
            diff.update(cx, |diff, cx| {
                diff.set_file_collapsed(line.path(), false, cx);
                jump_to_line(diff, &line, lines_above, cx);
            });
        }
        if !matches!(code, CodeToSearch::Opened(_)) {
            self.stand_at(line, window, cx);
        }
        if let Some(search) = &mut self.search {
            search.current = Some(next);
        }
        self.pause_following(cx);
        cx.notify();
    }

    /// Null when the page is not a group.
    fn shown_group(&self) -> Option<usize> {
        match &self.live.page {
            Page::Group(shown) => Some(shown.number),
            Page::PullRequest
            | Page::Overview
            | Page::WebPages
            | Page::AllChanges
            | Page::SinceComments(_) => None,
        }
    }

    /// Before everything while there is no code on screen.
    fn top_of_searched(&self, code: CodeToSearch, cx: &App) -> TopOfScreen {
        let Some(diff) = self.searched_diff(code) else {
            return TopOfScreen::default();
        };
        let live = &self.live;
        let groups_before = self.shown_group().filter(|_| code == CodeToSearch::Groups);
        let groups_before = &live.groups[..groups_before.unwrap_or(0)];
        let files_before = groups_before.iter().map(|group| live.files_of(group).len());
        TopOfScreen::find(diff.read(cx)).after(files_before.sum())
    }

    /// The hits to mark in this code.
    pub(super) fn mark_hits(&self, code: &Entity<DiffState>, cx: &App) -> Vec<DiffSpanHighlight> {
        let Some(search) = &self.search else {
            return Vec::new();
        };
        let searched = search.searched.as_ref();
        let searched = searched.and_then(|searched| self.searched_diff(searched.code));
        let is_searched = searched == Some(code);
        if !is_searched {
            return Vec::new();
        }
        let hits = search.hits.iter().enumerate();
        hits.map(|(number, hit)| {
            let mark = DiffSpanHighlight::new(hit.line.clone(), hit.columns.clone());
            if search.current == Some(number) {
                mark.with_background(cx.theme().warning)
                    .with_foreground(cx.theme().warning_foreground)
            } else {
                mark
            }
        })
        .collect()
    }

    pub(super) fn show_search(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let search = self.search.as_ref()?;
        let button = |id: &'static str, icon: IconName, text: String| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(text.clone())
                .accessibility_label(text)
        };
        let has_no_hits = search.hits.is_empty();
        let previous = button(
            "previous-hit",
            IconName::ChevronUp,
            t!("search.previous").to_string(),
        )
        .disabled(has_no_hits)
        .on_click(cx.listener(|review, _, window, cx| {
            review.go_to_hit(Step::Previous, window, cx);
        }));
        let next = button(
            "next-hit",
            IconName::ChevronDown,
            t!("search.next").to_string(),
        )
        .disabled(has_no_hits)
        .on_click(cx.listener(|review, _, window, cx| {
            review.go_to_hit(Step::Next, window, cx);
        }));
        let close = button(
            "close-search",
            IconName::Close,
            t!("search.close").to_string(),
        )
        .on_click(cx.listener(|review, _, _, cx| review.close_search(cx)));
        let all_files = Button::new("search-all-files")
            .outline()
            .small()
            .label(t!("search.all_files").to_string())
            .tooltip(t!("search.all_files_hint").to_string())
            .disabled(search.input.read(cx).value().is_empty())
            .on_click(cx.listener(|review, _, _, cx| review.search_all_files(cx)));
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .w(rems(FIELD_WIDTH_REMS))
                    .child(Input::new(&search.input).small()),
            )
            .child(div().flex().flex_none().child(previous).child(next))
            .child(all_files)
            .child(
                div()
                    .flex_1()
                    .text_color(cx.theme().muted_foreground)
                    .child(search.text_for_count(cx)),
            )
            .child(close);
        Some(row.into_any_element())
    }
}

impl Search {
    fn text_for_count(&self, cx: &App) -> String {
        if self.input.read(cx).value().is_empty() {
            return String::new();
        }
        let count = self.hits.len();
        match self.current {
            _ if count == 0 => t!("search.nothing").to_string(),
            Some(current) if self.has_more => t!(
                "search.position_of_many",
                number = current + 1,
                count = count
            )
            .to_string(),
            Some(current) => t!("search.position", number = current + 1, count = count).to_string(),
            None if self.has_more => t!("search.found_many", count = count).to_string(),
            None => t!("search.found", count = count).to_string(),
        }
    }
}

fn find_hits(files: &[SearchedFile], text: &SearchedText, most: usize) -> Vec<Hit> {
    let files = files.iter().enumerate();
    files
        .flat_map(|(number, searched)| {
            let lines = searched.file.source_lines();
            lines.map(move |line| (number, searched.group, line))
        })
        .flat_map(|(file, group, (line, code))| {
            text.find_in(code).map(move |columns| Hit {
                file,
                group,
                line: line.clone(),
                columns,
            })
        })
        .take(most)
        .collect()
}

/// Starts from what is on screen, and goes round at the end.
fn find_next(hits: &[Hit], current: Option<usize>, top: TopOfScreen, step: Step) -> Option<usize> {
    let count = hits.len();
    if count == 0 {
        return None;
    }
    let is_above = |hit: &Hit| top.is_below(hit.file, &hit.line);
    let next = match (current, step) {
        (Some(current), Step::Next) => current + 1,
        (Some(current), Step::Previous) => current + count - 1,
        (None, Step::Next) => hits.iter().position(|hit| !is_above(hit)).unwrap_or(0),
        (None, Step::Previous) => hits.iter().rposition(is_above).unwrap_or(count - 1),
    };
    Some(next % count)
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::diff::DiffSide;

    use super::*;

    #[test]
    fn goes_from_what_is_on_screen_to_the_next_hit_and_round() {
        let hits: Vec<Hit> = [(0, 2), (0, 8), (1, 3)]
            .into_iter()
            .map(|(file, line)| Hit {
                file,
                group: None,
                line: DiffLinePosition::new("a", DiffSide::Modified, line),
                columns: 0..1,
            })
            .collect();
        let next = |current, top, step| {
            let top = TopOfScreen {
                new: top,
                old: (0, 0),
            };
            find_next(&hits, current, top, step)
        };

        assert_eq!(next(None, (0, 8), Step::Next), Some(1));
        assert_eq!(next(None, (0, 8), Step::Previous), Some(0));
        assert_eq!(next(None, (1, 4), Step::Next), Some(0));
        assert_eq!(next(None, (0, 1), Step::Previous), Some(2));
        assert_eq!(next(Some(2), (0, 1), Step::Next), Some(0));
        assert_eq!(next(Some(0), (0, 1), Step::Previous), Some(2));
        assert_eq!(
            find_next(&[], None, TopOfScreen::default(), Step::Next),
            None
        );
    }
}
