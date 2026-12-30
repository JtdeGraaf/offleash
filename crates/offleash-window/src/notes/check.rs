//! How it went when an agent checked its changes, and what is left. For the start page.

use std::collections::BTreeMap;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, Entity, IntoElement as _, ParentElement as _, Styled as _,
    Window, div,
};
use offleash_core::notes::{Check, NoteMatch, ProposedPattern};
use rust_i18n::t;

use crate::notes::cards::show_card;
use crate::notes::{NotesEvent, ReviewNotes, position_of};
use crate::sections::show_section;

impl ReviewNotes {
    /// Null when there is nothing to tell.
    pub fn show_check(notes: &Entity<Self>, cx: &App) -> Option<Div> {
        let shown = notes.read(cx);
        let found = shown.found.as_ref()?;
        let choose = |event: NotesEvent| {
            let (notes, event) = (notes.clone(), event);
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                let event = event.clone();
                notes.update(cx, |_, cx| cx.emit(event));
            }
        };
        let theme = cx.theme();
        let open: Vec<_> = found.open_matches().collect();
        let check = found.check.filter(|_| !found.notes.is_empty());
        let result = match check {
            Some(check) => Some(text_for_check(check)),
            None if !open.is_empty() => Some(t!("notes.not_checked").to_string()),
            None => None,
        };
        let waiting = found.notes.iter();
        let waiting =
            waiting.filter(|note| matches!(note.proposed_pattern, ProposedPattern::Waiting(_)));
        let waiting = waiting.count();
        let patterns = (waiting > 0).then(|| {
            let text = t!("notes.patterns_wait", count = waiting).to_string();
            div().text_color(theme.muted_foreground).child(text)
        });
        if result.is_none() && found.proposals.is_empty() && patterns.is_none() {
            return None;
        }
        let outdated = check.filter(|check| check.is_outdated).map(|_| {
            div()
                .text_color(theme.warning)
                .child(t!("notes.outdated").to_string())
        });
        let rows = shown.show_open(notes, &open, cx);
        let proposals = shown.proposed.iter().filter_map(|(id, proposed)| {
            let about = shown.comments.read(cx).find(*id)?.about.clone();
            let line = about.lines().map(|place| place.line);
            let place = about.path()?;
            let place = line.map_or_else(|| place.to_owned(), |line| format!("{place}:{line}"));
            let go_there = Button::new(("listed proposal", *id as usize))
                .link()
                .small()
                .label(place)
                .on_click(choose(NotesEvent::CommentChosen(*id)));
            let card = div().w_full().child(proposed.card.clone());
            let content = div().flex().flex_col().items_start().gap_2();
            Some(show_card(content.child(go_there).child(card), cx).mx_0())
        });
        let proposals: Vec<Div> = proposals.collect();
        let result = result.map(|text| div().child(text));
        let result = div()
            .flex()
            .flex_wrap()
            .gap_x_3()
            .children(result)
            .children(outdated);
        Some(
            show_section(t!("notes.title").to_string(), cx)
                .child(result)
                .children(rows)
                .children(patterns)
                .children(proposals),
        )
    }
}

impl ReviewNotes {
    /// A row for each note. One with more lines opens to those.
    fn show_open(&self, notes: &Entity<Self>, open: &[&NoteMatch], cx: &App) -> Vec<AnyElement> {
        let most = self.settings.most_found;
        let mut by_note: BTreeMap<i64, Vec<(usize, &NoteMatch)>> = BTreeMap::new();
        for (number, one) in open.iter().enumerate() {
            by_note.entry(one.note).or_default().push((number, one));
        }
        let show_line = |(number, one): &(usize, &NoteMatch), text: &str| {
            let place = format!("{}:{}", one.path, one.line);
            let (notes, line) = (notes.clone(), position_of(one));
            show_row(("open note", *number), text.to_owned(), place, cx).on_click(
                move |_, _, cx| {
                    let line = line.clone();
                    notes.update(cx, |_, cx| cx.emit(NotesEvent::LineChosen(line)));
                },
            )
        };
        let mut rows = Vec::new();
        for (id, lines) in &by_note {
            let Some(note) = self.find_note(*id) else {
                continue;
            };
            if let [line] = lines.as_slice() {
                rows.push(show_line(line, &note.text).into_any_element());
                continue;
            }
            let count = t!("notes.lines", count = lines.len()).to_string();
            let (notes, id) = (notes.clone(), *id);
            let row = show_row(("lines of note", id as usize), note.text.clone(), count, cx);
            let row = row.on_click(move |_, _, cx| {
                notes.update(cx, |notes, cx| notes.toggle_listed(id, cx));
            });
            rows.push(row.into_any_element());
            if !self.listed.contains(&id) {
                continue;
            }
            let shown = lines.iter().take(most);
            let shown = shown.map(|line| show_line(line, line.1.code.trim()));
            let more = lines.len().saturating_sub(most);
            let more = (more > 0).then(|| {
                let text = t!("notes.more", count = more).to_string();
                div().text_color(cx.theme().muted_foreground).child(text)
            });
            let lines = div().flex().flex_col().w_full().pl_4();
            rows.push(lines.children(shown).children(more).into_any_element());
        }
        rows
    }
}

/// What it is about, with where it is at the end.
fn show_row(id: (&'static str, usize), text: String, place: String, cx: &App) -> Button {
    let place = div()
        .flex_none()
        .text_color(cx.theme().muted_foreground)
        .child(place);
    Button::new(id)
        .ghost()
        .small()
        .w_full()
        .overflow_hidden()
        .accessibility_label(text.clone())
        .child(
            div()
                .flex()
                .w_full()
                .gap_2()
                .child(div().flex_1().min_w_0().truncate().child(text))
                .child(place),
        )
}

/// Such as `5 lines matched a note: 4 fixed, 1 doesn't fit`.
fn text_for_check(check: Check) -> String {
    let matched = check.matched();
    if matched == 0 {
        return t!("notes.nothing_matched").to_string();
    }
    let parts = [
        (check.fixed, t!("notes.fixed", count = check.fixed)),
        (
            check.does_not_fit,
            t!("notes.not_fitting", count = check.does_not_fit),
        ),
        (check.left, t!("notes.left", count = check.left)),
    ];
    let parts = parts.into_iter().filter(|(count, _)| *count > 0);
    let parts: Vec<String> = parts.map(|(_, text)| text.to_string()).collect();
    let parts = parts.join(", ");
    match matched {
        1 => t!("notes.matched_one", parts = parts).to_string(),
        count => t!("notes.matched", count = count, parts = parts).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_how_the_check_went() {
        let text = |fixed, does_not_fit, left| {
            text_for_check(Check {
                fixed,
                does_not_fit,
                left,
                is_outdated: false,
            })
        };

        assert_eq!(
            text(4, 1, 0),
            "5 lines matched a note: 4 fixed, 1 doesn't fit"
        );
        assert_eq!(text(0, 0, 1), "1 line matched a note: 1 still open");
        assert_eq!(
            text(0, 0, 0),
            "Your agent checked your notes. No line matched."
        );
    }
}
