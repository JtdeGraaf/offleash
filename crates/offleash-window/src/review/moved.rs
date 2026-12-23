//! Shows which code was only moved, and the way to where it was or went.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{
    Diff, DiffDecoration, DiffGutterMarker, DiffLinePosition, DiffLineRange, DiffSide,
};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{App, Entity, SharedString};
use offleash_core::moved::{MovedCode, MovedPiece};
use rust_i18n::t;

use crate::review::live::LiveChanges;
use crate::review::loaded::LoadedReview;

/// One side of moved code: the lines that were removed, or the ones that were added.
struct MovedSide<'a> {
    code: &'a MovedCode,
    side: DiffSide,
}

impl<'a> MovedSide<'a> {
    fn path(&self) -> &'a str {
        match self.side {
            DiffSide::Original => &self.code.from_path,
            DiffSide::Modified => &self.code.to_path,
        }
    }

    fn other(&self) -> Self {
        let side = match self.side {
            DiffSide::Original => DiffSide::Modified,
            DiffSide::Modified => DiffSide::Original,
        };
        Self {
            code: self.code,
            side,
        }
    }

    fn first_line_of(&self, piece: &MovedPiece) -> usize {
        match self.side {
            DiffSide::Original => piece.old_line,
            DiffSide::Modified => piece.new_line,
        }
    }

    fn start(&self) -> DiffLinePosition {
        let line = self.first_line_of(&self.code.pieces[0]);
        DiffLinePosition::new(self.path().to_owned(), self.side, line)
    }

    fn lines(&self) -> impl Iterator<Item = DiffLineRange> {
        self.code.pieces.iter().map(|piece| {
            let first = self.first_line_of(piece);
            let last = first + piece.count - 1;
            DiffLineRange::new(self.path().to_owned(), self.side, first, last)
        })
    }

    /// Tells where the other side is.
    fn text(&self) -> String {
        let other = self.other();
        let (path, line) = (other.path(), other.start().line());
        let has_changes = self.code.pieces.len() > 1;
        match (self.side, has_changes) {
            (DiffSide::Original, false) => t!("moved.to", path = path, line = line),
            (DiffSide::Original, true) => t!("moved.to_changed", path = path, line = line),
            (DiffSide::Modified, false) => t!("moved.from", path = path, line = line),
            (DiffSide::Modified, true) => t!("moved.from_changed", path = path, line = line),
        }
        .to_string()
    }
}

impl LiveChanges {
    /// Leaves out files that show only what is new since their review: their lines are not those of the whole change.
    fn moved_on_page(&self) -> impl Iterator<Item = MovedSide<'_>> {
        self.moved
            .iter()
            .flat_map(|code| {
                [DiffSide::Original, DiffSide::Modified].map(|side| MovedSide { code, side })
            })
            .filter(|moved| self.since_review_on_page(moved.path()).is_none())
    }

    pub(super) fn mark_moved(&self, cx: &App) -> Vec<DiffDecoration> {
        let background = cx.theme().info;
        self.moved_on_page()
            .flat_map(|moved| moved.lines().collect::<Vec<_>>())
            .map(|lines| DiffDecoration::new(lines).with_background(background))
            .collect()
    }

    /// How many removed and added lines of each file only moved.
    pub(super) fn count_moved(&self) -> HashMap<SharedString, usize> {
        let mut counts = HashMap::new();
        for moved in self.moved_on_page() {
            let count: usize = moved.code.pieces.iter().map(|piece| piece.count).sum();
            *counts.entry(moved.path().to_owned().into()).or_default() += count;
        }
        counts
    }
}

/// Puts a button beside every start of moved code.
pub(super) fn show_ways_to_moved(
    diff: Diff,
    live: &LiveChanges,
    review: Entity<LoadedReview>,
) -> Diff {
    let mut other_places = HashMap::new();
    let markers: Vec<DiffGutterMarker> = live
        .moved_on_page()
        .enumerate()
        .map(|(number, moved)| {
            other_places.insert(moved.start(), moved.other().start());
            DiffGutterMarker::new(("moved", number), moved.start()).with_label(moved.text())
        })
        .collect();
    let other_places = Rc::new(other_places);
    diff.gutter_markers(markers)
        .render_gutter_marker(move |marker, _, _| {
            let icon = match marker.position().side() {
                DiffSide::Original => IconName::ArrowRight,
                DiffSide::Modified => IconName::ArrowLeft,
            };
            let review = review.clone();
            let other_place = other_places[marker.position()].clone();
            Button::new(marker.id().clone())
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(marker.label().clone())
                .accessibility_label(marker.label().clone())
                .on_click(move |_, _, cx| {
                    let place = other_place.clone();
                    review.update(cx, |review, cx| review.show_line(place, cx));
                })
        })
}
