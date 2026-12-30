//! How it went when an agent checked its changes, and what is left. For the start page.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{App, ClickEvent, Div, Entity, ParentElement as _, Styled as _, Window, div};
use offleash_core::notes::Check;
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
        let quiet = theme.muted_foreground;
        let open: Vec<_> = found.open_matches().collect();
        let check = found.check.filter(|_| !found.notes.is_empty());
        let result = match check {
            Some(check) => Some(text_for_check(check)),
            None if !open.is_empty() => Some(t!("notes.not_checked").to_string()),
            None => None,
        };
        if result.is_none() && found.proposals.is_empty() {
            return None;
        }
        let outdated = check.filter(|check| check.is_outdated).map(|_| {
            div()
                .text_color(theme.warning)
                .child(t!("notes.outdated").to_string())
        });
        let most = shown.settings.most_found;
        let rows = open.iter().take(most).enumerate();
        let rows = rows.filter_map(|(number, one)| {
            let text = found.find_note(one.note)?.text.clone();
            let place = format!("{}:{}", one.path, one.line);
            let position = position_of(one);
            let row = show_row(("open note", number), text, place, cx);
            Some(row.on_click(choose(NotesEvent::LineChosen(position))))
        });
        let rows: Vec<Button> = rows.collect();
        let more = open.len().saturating_sub(most);
        let more = (more > 0).then(|| {
            div()
                .text_color(quiet)
                .child(t!("notes.more", count = more).to_string())
        });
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
                .children(more)
                .children(proposals),
        )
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
        assert_eq!(text(0, 0, 1), "1 line matched a note: 1 without an answer");
        assert_eq!(
            text(0, 0, 0),
            "Your agent checked your notes. No line matched."
        );
    }
}
