//! What the notes show between the code of a review.

use std::collections::BTreeSet;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{DiffAnnotation, DiffLinePosition};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, IntoElement, ParentElement as _,
    Styled as _, div,
};
use offleash_core::notes::{Note, NoteMatch, Verdict};
use rust_i18n::t;

use crate::comments::{BetweenCode, show_comment_status};
use crate::notes::{Doubted, Fold, FormAbout, ReviewNotes, text_for_times};

type Show = fn(&ReviewNotes, usize, &Context<ReviewNotes>) -> Option<Div>;

impl ReviewNotes {
    /// Where notes find something, and what the user has to decide about.
    pub fn show_between(
        notes: &Entity<Self>,
        place_on_page: impl Fn(&DiffLinePosition) -> Option<DiffLinePosition>,
        cx: &App,
    ) -> Vec<BetweenCode> {
        let shown = notes.read(cx);
        let mut between = Vec::new();
        let mut add = |place: Option<DiffAnnotation>, number: usize, show: Show| {
            let notes = notes.clone();
            between.extend(place.map(|place| BetweenCode {
                place,
                show: Box::new(move |cx| {
                    notes.update(cx, |notes, cx| match show(notes, number, cx) {
                        Some(content) => show_card(content, cx).into_any_element(),
                        // It was changed since the page was made.
                        None => div().into_any_element(),
                    })
                }),
            }));
        };
        let on_line = |id: ElementId, line: &DiffLinePosition| {
            Some(DiffAnnotation::line(id, place_on_page(line)?))
        };
        let on_comment = |id: ElementId, comment: i64| {
            let about = shown.comments.read(cx).find_about(comment)?;
            about.annotation(id, &place_on_page)
        };

        for (number, found) in shown.matches().enumerate() {
            let place = on_line(("note match", number).into(), &super::position_of(found));
            add(place, number, Self::show_match);
        }
        for id in shown.asked(cx) {
            let place = on_comment(("asked note", id as usize).into(), id);
            add(place, id as usize, |notes, id, cx| {
                Some(notes.show_asked(id as i64, cx))
            });
        }
        if let Some(same) = shown.same {
            let place = on_comment("same note".into(), same.comment);
            add(place, 0, |notes, _, cx| notes.show_same(cx));
        }
        if let Some(doubted) = &shown.doubted {
            let place = on_line("doubted note".into(), &doubted.place);
            add(place, 0, |notes, _, cx| notes.show_doubted(cx));
        }
        if let Some(open) = &shown.open {
            let id = "note form".into();
            let place = match &open.about {
                FormAbout::Comment(comment) => on_comment(id, *comment),
                FormAbout::Note(_, line) => on_line(id, line),
            };
            add(place, 0, |notes, _, _| {
                let form = notes.open.as_ref()?.form.clone();
                Some(div().child(form))
            });
        }
        for (id, proposed) in &shown.proposed {
            let place = on_comment(("note proposal", *id as usize).into(), *id);
            let card = proposed.card.clone();
            if let Some(place) = place.filter(|_| !shown.is_open_for(*id)) {
                between.push(BetweenCode {
                    place,
                    show: Box::new(move |cx| {
                        show_card(div().child(card.clone()), cx).into_any_element()
                    }),
                });
            }
        }
        between
    }

    /// Those that the user has something to see about.
    pub(super) fn matches(&self) -> impl Iterator<Item = &NoteMatch> {
        let matches = self.found.iter().flat_map(|found| &found.matches);
        matches.filter(|found| match found.verdict {
            Verdict::Nothing | Verdict::DoesNotFit(_) => true,
            Verdict::Fine | Verdict::Asked => false,
        })
    }

    pub(super) fn is_open_for(&self, comment: i64) -> bool {
        let open = self.open.as_ref().map(|open| &open.about);
        matches!(open, Some(FormAbout::Comment(shown)) if *shown == comment)
    }

    fn show_match(&self, number: usize, cx: &Context<Self>) -> Option<Div> {
        let found = self.matches().nth(number)?;
        let note = self.find_note(found.note)?;
        let quiet = cx.theme().muted_foreground;
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let reason = match &found.verdict {
            Verdict::DoesNotFit(reason) => {
                Some(t!("notes.does_not_fit", text = note.text, reason = reason).to_string())
            }
            _ => None,
        };
        let fold = |id: &'static str, text: String, fold: Fold| {
            let found = found.clone();
            Button::new((id, number))
                .link()
                .small()
                .label(text)
                .on_click(cx.listener(move |notes, _, _, cx| notes.toggle(&found, fold, cx)))
        };
        if let Some(reason) = &reason
            && !self.is_unfolded(found, Fold::Whole)
        {
            let show = fold("show note", t!("notes.show").to_string(), Fold::Whole);
            let reason = div().min_w_0().truncate().child(reason.clone());
            let row = div().flex().items_center().gap_2().text_color(quiet);
            return Some(row.child(reason).child(show));
        }
        let choices = self.show_match_choices(number, found, cx);
        if reason.is_none()
            && self.is_repeated(number, found)
            && !self.is_unfolded(found, Fold::Repeated)
        {
            let text = t!("notes.found_again", text = note.text).to_string();
            let text = div().flex_1().min_w_0().truncate().child(text);
            let show = fold("show note", t!("notes.show").to_string(), Fold::Repeated);
            let row = div().flex().items_center().gap_2().text_color(quiet);
            return Some(row.child(text).child(show).child(choices));
        }

        let has_fix = self.is_unfolded(found, Fold::EarlierFix);
        let see_fix = note.fix.as_ref().map(|_| {
            let text = if has_fix {
                t!("notes.hide_fix")
            } else {
                t!("notes.see_fix")
            };
            fold("see earlier fix", text.to_string(), Fold::EarlierFix)
        });
        let fix = note.fix.as_deref().filter(|_| has_fix);
        let title = div().text_color(quiet).child(t!("notes.found").to_string());
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .whitespace_normal()
                .child(title)
                .child(note.text.clone())
                .children(reason.map(|reason| div().text_color(quiet).child(reason)))
                .children(fix.map(|fix| show_fix(fix, cx)))
                .child(
                    row()
                        .child(div().text_color(quiet).child(text_for_times(note)))
                        .children(see_fix)
                        .child(div().flex_1())
                        .child(choices),
                ),
        )
    }

    fn show_match_choices(&self, number: usize, found: &NoteMatch, cx: &Context<Self>) -> Div {
        let (sent, fine) = (found.clone(), found.clone());
        let send = Button::new(("send note", number))
            .outline()
            .small()
            .label(t!("notes.send").to_string())
            .tooltip(t!("notes.send_hint").to_string())
            .on_click(cx.listener(move |notes, _, _, cx| {
                notes.send_as_comment(sent.clone(), cx);
            }));
        let fine = Button::new(("note is fine", number))
            .ghost()
            .small()
            .label(t!("notes.fine").to_string())
            .tooltip(t!("notes.fine_hint").to_string())
            .on_click(cx.listener(move |notes, _, _, cx| notes.say_fine(fine.clone(), cx)));
        div().flex().flex_none().gap_2().child(send).child(fine)
    }

    /// Whether the user sees the whole note higher in the same file.
    fn is_repeated(&self, number: usize, found: &NoteMatch) -> bool {
        self.matches().take(number).any(|earlier| {
            earlier.note == found.note
                && earlier.path == found.path
                && earlier.verdict == Verdict::Nothing
        })
    }

    /// The comments for which an agent did not propose anything yet.
    pub(super) fn asked(&self, cx: &App) -> BTreeSet<i64> {
        let sending = self.comments.read(cx).sending_about();
        let asked = self.requests.keys().copied().chain(sending);
        asked
            .filter(|id| !self.proposed.contains_key(id) && !self.is_open_for(*id))
            .collect()
    }

    /// While an agent is working on it, or when it answered without a proposal.
    fn show_asked(&self, comment: i64, cx: &Context<Self>) -> Div {
        let button = |id: &'static str, text: String| {
            let id = (id, comment as usize);
            Button::new(id).small().label(text)
        };
        let by_hand = button("write note", t!("notes.edit").to_string());
        let by_hand = by_hand
            .ghost()
            .on_click(cx.listener(move |notes, _, window, cx| {
                notes.edit_by_hand(comment, window, cx);
            }));
        let stop = cx.listener(move |notes: &mut Self, _: &ClickEvent, _, cx| {
            notes.drop_proposal(comment, cx);
        });
        let quiet = cx.theme().muted_foreground;
        let card = div().flex().flex_col().gap_2().whitespace_normal();
        let request = self.requests.get(&comment);
        let refused = request.filter(|request| self.known_answers.contains(&request.id));
        if let Some(refused) = refused {
            let text = match &refused.answer {
                Some(answer) => t!("notes.refused", reason = answer),
                None => t!("notes.refused_without_reason"),
            };
            let again = button("ask again", t!("notes.ask_again").to_string())
                .outline()
                .on_click(cx.listener(move |notes, _, _, cx| notes.ask_agent(comment, cx)));
            let decline = button("stop asking", t!("notes.decline").to_string())
                .ghost()
                .on_click(stop);
            let choices = div().flex().flex_wrap().gap_2();
            return card
                .child(text.to_string())
                .child(choices.child(again).child(by_hand).child(decline));
        }
        let cancel = button("stop asking", t!("notes.stop_changing").to_string())
            .ghost()
            .on_click(stop);
        let session = self.comments.read(cx).session();
        let status = request
            .map(|request| show_comment_status(request, session, &t!("comment.request"), cx));
        let text = div().child(t!("notes.agent_asked").to_string());
        let text = div().flex_1().min_w_0().text_color(quiet).child(text);
        let row = div().flex().items_center().gap_2();
        card.child(
            row.child(text.children(status))
                .child(by_hand)
                .child(cancel),
        )
    }

    fn show_same(&self, cx: &Context<Self>) -> Option<Div> {
        let same = self.same?;
        let note = self.find_note(same.note)?;
        let text = t!("notes.same", text = note.text).to_string();
        let count = Button::new("count with same note")
            .primary()
            .small()
            .label(t!("notes.count_with_same").to_string())
            .on_click(cx.listener(|notes, _, _, cx| notes.count_with_same(cx)));
        let another = Button::new("make another note")
            .ghost()
            .small()
            .label(t!("notes.make_another").to_string())
            .on_click(cx.listener(move |notes, _, _, cx| notes.ask_agent(same.comment, cx)));
        let cancel = Button::new("leave same note")
            .ghost()
            .small()
            .label(t!("notes.stop_changing").to_string())
            .on_click(cx.listener(|notes, _, _, cx| {
                notes.same = None;
                cx.notify();
            }));
        let choices = div().flex().gap_2();
        let choices = choices.child(count).child(another).child(cancel);
        let card = div().flex().flex_col().gap_2().whitespace_normal();
        Some(card.child(text).child(choices))
    }

    fn show_doubted(&self, cx: &Context<Self>) -> Option<Div> {
        let Doubted {
            note: id,
            place,
            has_tried_to_delete,
        } = self.doubted.as_ref()?;
        let Note { text, .. } = self.find_note(*id)?;
        let question = t!("notes.doubted", text = text);
        let (id, place) = (*id, place.clone());
        let change = Button::new("change doubted note")
            .outline()
            .small()
            .label(t!("notes.change").to_string())
            .on_click(cx.listener(move |notes, _, window, cx| {
                notes.change_note(id, place.clone(), window, cx);
            }));
        let keep = Button::new("keep doubted note")
            .ghost()
            .small()
            .label(t!("notes.keep").to_string())
            .on_click(cx.listener(|notes, _, _, cx| notes.keep_doubted(cx)));
        let delete = show_delete("delete doubted note".into(), *has_tried_to_delete)
            .on_click(cx.listener(|notes, _, _, cx| notes.delete_doubted(cx)));
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .whitespace_normal()
                .child(question.to_string())
                .child(div().flex().gap_2().child(change).child(keep).child(delete)),
        )
    }
}

/// The second click deletes.
pub(super) fn show_delete(id: ElementId, has_tried: bool) -> Button {
    let button = Button::new(id).small();
    if has_tried {
        let text = t!("notes.surely_delete").to_string();
        button.danger().label(text)
    } else {
        button.ghost().label(t!("notes.delete").to_string())
    }
}

/// Not filled, so it looks different from the user's own comments.
pub(super) fn show_card(content: Div, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .mx_4()
        .my_2()
        .p_3()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .font_family(theme.font_family.clone())
        .text_sm()
        .child(content)
}

/// The code before and after, with the sign in front of each line.
fn show_fix(fix: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let lines = fix.lines().map(|line| {
        let color = match line.chars().next() {
            Some('+') => theme.success,
            Some('-') => theme.danger,
            _ => theme.muted_foreground,
        };
        div()
            .w_full()
            .truncate()
            .text_color(color)
            .child(line.to_owned())
    });
    div()
        .flex()
        .flex_col()
        .w_full()
        .px_3()
        .py_2()
        .rounded(theme.radius)
        .bg(theme.muted)
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .children(lines)
        .into_any_element()
}
