//! Small buttons between the line numbers and the code.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffGutterMarker, DiffLinePosition};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{App, Entity, SharedString, Styled as _};

use crate::comments::{Comments, color_of_pull_request};

pub(super) struct Mark {
    pub(super) position: DiffLinePosition,
    /// Shown under the pointer.
    pub(super) text: SharedString,
    pub(super) icon: Icon,
    pub(super) open: Rc<dyn Fn(&mut App)>,
}

/// A mark beside every line that others discussed on the pull request.
pub(super) fn mark_discussions(
    comments: &Entity<Comments>,
    place_on_page: impl Fn(&DiffLinePosition) -> Option<DiffLinePosition>,
    cx: &App,
) -> Vec<Mark> {
    let discussed = comments.read(cx).mark_discussions(place_on_page);
    let color = color_of_pull_request(cx);
    let marks = discussed.into_iter().map(|mark| {
        let comments = comments.clone();
        Mark {
            position: mark.position,
            text: mark.text,
            icon: Icon::from(assets::IconName::MessageSquareText).text_color(color),
            open: Rc::new(move |cx| {
                comments.update(cx, |comments, cx| {
                    comments.toggle_discussions(&mark.links, cx);
                });
            }),
        }
    });
    marks.collect()
}

/// A line has room for one mark, so the first one wins.
pub(super) fn show_marks(diff: Diff, marks: impl IntoIterator<Item = Mark>) -> Diff {
    let mut by_position: HashMap<DiffLinePosition, Mark> = HashMap::new();
    for mark in marks {
        by_position.entry(mark.position.clone()).or_insert(mark);
    }
    let markers: Vec<DiffGutterMarker> = by_position
        .values()
        .map(|mark| {
            let place = &mark.position;
            let id = format!("mark {} {:?} {}", place.path(), place.side(), place.line());
            DiffGutterMarker::new(SharedString::from(id), place.clone())
                .with_label(mark.text.clone())
        })
        .collect();
    diff.gutter_markers(markers)
        .render_gutter_marker(move |marker, _, _| {
            let mark = &by_position[marker.position()];
            let open = mark.open.clone();
            Button::new(marker.id().clone())
                .ghost()
                .xsmall()
                .icon(mark.icon.clone())
                .tooltip(marker.label().clone())
                .accessibility_label(marker.label().clone())
                .on_click(move |_, _, cx| open(cx))
        })
}
