//! The lines an agent changed for its answers, as buttons that lead there.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::DiffFile;
use gpui_kit::{Context, Div, ParentElement as _, SharedString, Styled as _, div};
use offleash_core::comments::{Comment, CommentPlace};

use crate::comments::line::CommentedLine;
use crate::comments::{Comments, PlaceChosen};

/// A line of an answer, wherever edits move it.
#[derive(Clone)]
pub(super) struct AnswerPlace {
    /// The answers to a comment, counted from 0.
    answer: usize,
    saved: CommentPlace,
    line: CommentedLine,
    /// Whether the window had the code that the agent named. It can answer sooner than the window reads its edit.
    is_known: bool,
}

/// `shown` is what is on screen already, which knows where edits moved the lines.
pub(super) fn find_places(
    comment: &Comment,
    shown: &[AnswerPlace],
    files: &[DiffFile],
) -> Vec<AnswerPlace> {
    let earlier = comment.earlier.iter().map(|exchange| &exchange.places);
    let by_answer = earlier.chain([&comment.places]).enumerate();
    let saved = by_answer.flat_map(|(answer, places)| places.iter().map(move |one| (answer, one)));
    saved
        .map(|(answer, saved)| {
            let known = shown
                .iter()
                .find(|one| one.answer == answer && one.saved == *saved);
            known.cloned().unwrap_or_else(|| {
                let mut line = CommentedLine::from(saved);
                let is_known = line.has_its_code(files);
                line.find_again(files);
                AnswerPlace {
                    answer,
                    saved: saved.clone(),
                    line,
                    is_known,
                }
            })
        })
        .collect()
}

pub(super) fn follow_code(places: &mut [AnswerPlace], before: &[DiffFile], now: &[DiffFile]) {
    for place in places {
        let named = CommentedLine::from(&place.saved);
        if !place.is_known && named.has_its_code(now) {
            place.line = named;
            place.is_known = true;
            continue;
        }
        place.line.follow_code(before, now);
    }
}

/// Null when the agent named no lines for this answer.
pub(super) fn show_places(
    comment: i64,
    places: &[AnswerPlace],
    answer: usize,
    cx: &Context<Comments>,
) -> Option<Div> {
    let of_answer = places
        .iter()
        .enumerate()
        .filter(|(_, place)| place.answer == answer);
    let buttons: Vec<Button> = of_answer
        .map(|(number, place)| {
            let position = place.line.position.clone();
            let path = position.path().clone();
            let name = path.rsplit('/').next().unwrap_or_default();
            let id = SharedString::from(format!("place {comment} {number}"));
            Button::new(id)
                .link()
                .xsmall()
                .label(format!("{name}:{}", position.line()))
                .tooltip(path.clone())
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(PlaceChosen(position.clone()));
                }))
        })
        .collect();
    let has_any = !buttons.is_empty();
    has_any.then(|| div().flex().flex_wrap().gap_3().pl_2().children(buttons))
}

#[cfg(test)]
mod tests {
    use offleash_core::comments::Side;

    use super::*;

    #[test]
    fn a_line_named_before_the_window_read_the_edit_stays_where_the_agent_said() {
        let saved = CommentPlace {
            path: "a".to_owned(),
            side: Side::New,
            line: 3,
            lines_above: 0,
            code: "}".to_owned(),
        };
        let read = |lines: &str, count: usize| {
            let patch = format!("--- a/a\n+++ b/a\n@@ -0,0 +1,{count} @@\n{lines}");
            DiffFile::parse(&patch).unwrap()
        };
        // The same text is somewhere else in the old code.
        let before = read("+}\n+two\n+three\n", 3);
        let edited = read("+}\n+new\n+}\n+three\n", 4);
        let line = CommentedLine::from(&saved);
        let mut places = [AnswerPlace {
            answer: 0,
            saved,
            line,
            is_known: false,
        }];
        places[0].line.find_again(&before);
        assert_eq!(places[0].line.position.line(), 1);

        follow_code(&mut places, &before, &edited);
        assert_eq!(places[0].line.position.line(), 3);

        let later = read("+top\n+}\n+new\n+}\n+three\n", 5);
        follow_code(&mut places, &edited, &later);
        assert_eq!(places[0].line.position.line(), 4);
    }
}
