//! Searches the code on screen.

use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{DiffLinePosition, DiffSpanHighlight, DiffState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, Focusable as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, div, rems,
};
use offleash_core::search::SearchedText;
use rust_i18n::t;

use crate::peek::PeekContent;
use crate::review::live::jump_to_line;
use crate::review::stepping::{Step, TopOfScreen};
use crate::review::{Content, Review};

const FIELD_WIDTH_REMS: f32 = 20.;

pub(super) struct Search {
    input: Entity<InputState>,
    /// In the code a link opened, for as long as that is there. Otherwise on the page.
    is_in_opened_code: bool,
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
    /// The number of the file on the page.
    file: usize,
    line: DiffLinePosition,
    columns: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SearchedCode {
    text: SharedString,
    diff: EntityId,
    version: usize,
}

impl Review {
    /// Opens the search, or goes back to it. The start page has no code, so from there it searches all changes.
    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Content::Changes(live) = &self.content else {
            return;
        };
        let opened_code = self.opened_code().cloned();
        let is_in_opened_code = opened_code
            .as_ref()
            .is_some_and(|code| code.focus_handle(cx).contains_focused(window, cx));
        if live.shown_diff().is_none() && !is_in_opened_code {
            self.remember_spot(cx);
            self.show_all_changes(cx);
        }
        let selected = self
            .code_to_search(is_in_opened_code)
            .map(|code| code.read(cx).selected_text(cx))
            .filter(|text| !text.is_empty() && !text.contains('\n'));

        let input = match &mut self.search {
            Some(search) => {
                search.is_in_opened_code |= is_in_opened_code;
                search.input.clone()
            }
            None => {
                let input = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(t!("search.placeholder").to_string())
                });
                let typing = cx.subscribe_in(&input, window, |review, _, event, window, cx| {
                    if let InputEvent::PressEnter { shift, .. } = event {
                        let step = if *shift { Step::Previous } else { Step::Next };
                        review.go_to_hit(step, window, cx);
                    }
                    cx.notify();
                });
                self.search = Some(Search {
                    input: input.clone(),
                    is_in_opened_code,
                    hits: Vec::new(),
                    has_more: false,
                    current: None,
                    searched: None,
                    _typing: typing,
                });
                input
            }
        };
        input.update(cx, |input, cx| {
            if let Some(selected) = selected {
                input.set_value(selected, window, cx);
            }
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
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

    fn code_to_search(&self, is_in_opened_code: bool) -> Option<&Entity<DiffState>> {
        let Content::Changes(live) = &self.content else {
            return None;
        };
        self.opened_code()
            .filter(|_| is_in_opened_code)
            .or_else(|| live.shown_diff())
    }

    /// Searches again when the text or the code is different now.
    pub(super) fn update_search(&mut self, cx: &App) {
        let (Some(search), Content::Changes(live)) = (&self.search, &self.content) else {
            return;
        };
        let code = self.code_to_search(search.is_in_opened_code).cloned();
        let text = search.input.read(cx).value();
        let searched = code.as_ref().map(|code| SearchedCode {
            text: text.clone(),
            diff: code.entity_id(),
            version: live.code_version.get(),
        });
        if search.searched == searched {
            return;
        }
        let is_same_text = search.searched.as_ref().map(|before| &before.text) == Some(&text);
        let most = live.settings.most_search_hits;
        let mut hits = match (&code, SearchedText::new(&text)) {
            (Some(code), Some(text)) => find_hits(code.read(cx), &text, most + 1),
            _ => Vec::new(),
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
            self.open_search(window, cx);
            return;
        }
        self.update_search(cx);
        let (Some(search), Content::Changes(live)) = (&self.search, &self.content) else {
            return;
        };
        let Some(code) = self.code_to_search(search.is_in_opened_code).cloned() else {
            return;
        };
        let top = TopOfScreen::find(code.read(cx));
        let Some(next) = find_next(&search.hits, search.current, top, step) else {
            return;
        };
        let line = search.hits[next].line.clone();
        let lines_above = live.settings.lines_above_edit;
        code.update(cx, |code, cx| jump_to_line(code, &line, lines_above, cx));
        if let Some(search) = &mut self.search {
            search.current = Some(next);
        }
        self.pause_following(cx);
        cx.notify();
    }

    /// The hits to mark in this code.
    pub(super) fn mark_hits(&self, code: &Entity<DiffState>, cx: &App) -> Vec<DiffSpanHighlight> {
        let Some(search) = &self.search else {
            return Vec::new();
        };
        let is_searched = search
            .searched
            .as_ref()
            .is_some_and(|searched| searched.diff == code.entity_id());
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

fn find_hits(code: &DiffState, text: &SearchedText, most: usize) -> Vec<Hit> {
    let files = code.files().iter().enumerate();
    files
        .flat_map(|(number, file)| file.source_lines().map(move |line| (number, line)))
        .flat_map(|(file, (line, code))| {
            text.find_in(code).map(move |columns| Hit {
                file,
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
