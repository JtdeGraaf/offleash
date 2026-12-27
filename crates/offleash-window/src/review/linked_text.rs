//! A text of an AI tool in which the reader can click on the files and the code it names.

use std::ops::Range;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{Context, HighlightStyle, InteractiveText, SharedString, StyledText};
use offleash_core::named_places::{LinkedText, link_names};

use crate::review::ShownPlace;
use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;

impl LiveChanges {
    /// `closest` are the files the text is about.
    pub(super) fn link_names(&self, text: &str, closest: &[String]) -> LinkedText {
        let changes = self.changes.files().iter();
        let changed = changes.map(|change| change.path.clone()).collect();
        link_names(text, &self.index, closest, &changed)
    }
}

pub(super) fn show_linked_text(
    id: SharedString,
    linked: &LinkedText,
    cx: &Context<LoadedReview>,
) -> InteractiveText {
    let color = HighlightStyle::color(cx.theme().link);
    let ranges: Vec<Range<usize>> = linked.links.iter().map(|link| link.range.clone()).collect();
    let highlights = ranges.iter().map(|range| (range.clone(), color));
    let text = StyledText::new(linked.text.clone()).with_highlights(highlights);
    let places = linked.links.iter().map(|link| ShownPlace {
        path: link.path.clone(),
        line: link.line,
    });
    let places: Vec<ShownPlace> = places.collect();
    let review = cx.weak_entity();
    InteractiveText::new(id, text).on_click(ranges, move |clicked, _, cx| {
        let place = places[clicked].clone();
        // The review can only be gone when its tab just closed.
        let _ = review.update(cx, |review, cx| review.show_place(place, cx));
    })
}
