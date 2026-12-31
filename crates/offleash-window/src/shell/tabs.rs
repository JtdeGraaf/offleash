//! Which reviews are open, and which one is on screen. Reviews that are together have one tab in the strip.

use std::collections::HashSet;
use std::ops::Range;

use gpui_kit::SharedString;

use crate::jump::Step;
use crate::review::OpenedFrom;

pub struct OpenReview<Review> {
    pub from: OpenedFrom,
    pub review: Review,
    /// An AI tool opened it while the user was reading something else.
    pub is_unseen: bool,
    /// Null for a review on its own.
    pub together: Option<Together>,
    /// Whether it was the last one on screen of those together.
    is_in_front: bool,
}

/// What a review is together with the reviews beside it that have the same number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Together {
    pub number: usize,
    pub title: SharedString,
}

pub struct Tabs<Review> {
    reviews: Vec<OpenReview<Review>>,
    /// Null for the inbox.
    shown: Option<usize>,
    /// The last number of reviews that were put together.
    last_number: usize,
}

impl<Review> Tabs<Review> {
    pub fn new() -> Self {
        Self {
            reviews: Vec::new(),
            shown: None,
            last_number: 0,
        }
    }

    pub fn reviews(&self) -> &[OpenReview<Review>] {
        &self.reviews
    }

    pub fn shown(&self) -> Option<usize> {
        self.shown
    }

    /// The first one that `is_wanted`.
    pub fn find(&self, is_wanted: impl FnMut(&OpenReview<Review>) -> bool) -> Option<usize> {
        self.reviews.iter().position(is_wanted)
    }

    pub fn add(&mut self, from: OpenedFrom, review: Review) -> usize {
        self.reviews.push(OpenReview {
            from,
            review,
            is_unseen: false,
            together: None,
            is_in_front: false,
        });
        self.reviews.len() - 1
    }

    /// Another review in the same tab.
    pub fn replace(&mut self, index: usize, from: OpenedFrom, review: Review) {
        let open = &mut self.reviews[index];
        open.from = from;
        open.review = review;
    }

    pub fn show(&mut self, shown: Option<usize>) {
        self.shown = shown;
        let Some(shown) = shown else {
            return;
        };
        let tab = self.tab_of(shown);
        for (index, open) in self.reviews.iter_mut().enumerate() {
            if tab.contains(&index) {
                open.is_in_front = index == shown;
            }
        }
        self.reviews[shown].is_unseen = false;
    }

    pub fn mark_unseen(&mut self, index: usize) {
        self.reviews[index].is_unseen = self.shown != Some(index);
    }

    /// The reviews in each tab of the strip.
    pub fn in_strip(&self) -> Vec<Range<usize>> {
        let is_same = |one: &OpenReview<Review>, next: &OpenReview<Review>| {
            one.together.is_some() && one.together == next.together
        };
        let mut start = 0;
        let tabs = self.reviews.chunk_by(is_same).map(|tab| {
            let first = start;
            start += tab.len();
            first..start
        });
        tabs.collect()
    }

    /// All reviews in the same tab of the strip.
    pub fn tab_of(&self, index: usize) -> Range<usize> {
        let mut tabs = self.in_strip().into_iter();
        tabs.find(|tab| tab.contains(&index))
            .unwrap_or(index..index + 1)
    }

    /// The one to show for a tab of the strip: the last one that was on screen, or else the first.
    pub fn front_of(&self, tab: &Range<usize>) -> usize {
        let mut reviews = tab.clone();
        reviews
            .find(|&index| self.reviews[index].is_in_front)
            .unwrap_or(tab.start)
    }

    /// In this order, at the place of the first one. When some of them were together under this title before, the others
    /// of that time stay with them.
    pub fn put_together(&mut self, title: SharedString, wanted: &[usize]) {
        let mut added = HashSet::new();
        let wanted = wanted.iter().copied().filter(|&index| added.insert(index));
        let wanted: Vec<usize> = wanted.collect();
        let before = wanted.iter().find_map(|&index| {
            let together = self.reviews[index].together.as_ref();
            together.filter(|together| together.title == title).cloned()
        });
        let together = before.clone().unwrap_or_else(|| {
            self.last_number += 1;
            let number = self.last_number;
            Together { number, title }
        });
        let is_known = |index: &usize| before.is_some() && self.reviews[*index].together == before;
        let known = (0..self.reviews.len()).filter(is_known);
        let known = known.filter(|index| !added.contains(index));
        let moved: Vec<usize> = known.chain(wanted).collect();
        let Some(&first) = moved.iter().min() else {
            return;
        };
        // Not in the middle of what else is in that tab.
        let place = self.tab_of(first).end;
        let left = (0..self.reviews.len()).filter(|index| !moved.contains(index));
        let (before, after): (Vec<usize>, Vec<usize>) = left.partition(|&index| index < place);
        let order: Vec<usize> = [before, moved.clone(), after].concat();
        for index in moved {
            self.leave(index);
            self.reviews[index].together = Some(together.clone());
        }
        self.put_in_order(&order);
        self.leave_lone_ones();
    }

    /// `order` has every review once.
    fn put_in_order(&mut self, order: &[usize]) {
        let shown = self.shown;
        self.shown = shown.and_then(|shown| order.iter().position(|&index| index == shown));
        let mut reviews: Vec<_> = self.reviews.drain(..).map(Some).collect();
        let in_order = order.iter().filter_map(|&index| reviews[index].take());
        self.reviews = in_order.collect();
    }

    pub fn take_apart(&mut self, index: usize) {
        for index in self.tab_of(index) {
            self.leave(index);
        }
    }

    fn leave(&mut self, index: usize) {
        self.reviews[index].together = None;
        self.reviews[index].is_in_front = false;
    }

    /// One review is not together with anything.
    fn leave_lone_ones(&mut self) {
        for tab in self.in_strip() {
            if tab.len() == 1 {
                self.leave(tab.start);
            }
        }
    }

    /// When it was on screen, the one that takes its place is next, or else the one before it, or else the inbox.
    pub fn close(&mut self, index: usize) {
        self.reviews.remove(index);
        self.leave_lone_ones();
        let last = self.reviews.len().checked_sub(1);
        self.shown = match self.shown {
            Some(shown) if shown > index => Some(shown - 1),
            Some(shown) => last.map(|last| shown.min(last)),
            None => None,
        };
    }

    /// For a review that became the same as `other`.
    pub fn close_for(&mut self, index: usize, other: usize) {
        if self.shown == Some(index) {
            self.show(Some(other));
        }
        self.close(index);
    }

    /// The inbox counts as the first tab, and comes after the last one again.
    pub fn next(&self, step: Step) -> Option<usize> {
        let strip = self.in_strip();
        let tabs = strip.len() + 1;
        let shown = self.shown.and_then(|shown| {
            let mut tabs = strip.iter();
            tabs.position(|tab| tab.contains(&shown))
        });
        let shown = shown.map_or(0, |shown| shown + 1);
        let next = match step {
            Step::Next => (shown + 1) % tabs,
            Step::Previous => (shown + tabs - 1) % tabs,
        };
        Some(self.front_of(&strip[next.checked_sub(1)?]))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn closing_a_tab_keeps_the_one_on_screen_or_shows_its_neighbour() {
        for (shown, closed, left, shown_after) in [
            (Some("b"), 0, ["b", "c"], Some("b")),
            (Some("b"), 2, ["a", "b"], Some("b")),
            (Some("b"), 1, ["a", "c"], Some("c")),
            (Some("c"), 2, ["a", "b"], Some("b")),
            (None, 1, ["a", "c"], None),
        ] {
            let mut tabs = three_tabs(shown);

            tabs.close(closed);

            assert_eq!(names(&tabs), left);
            assert_eq!(name_on_screen(&tabs), shown_after);
        }
    }

    #[test]
    fn closing_the_last_tab_shows_the_inbox() {
        let mut tabs = Tabs::new();
        let only = tabs.add(from("main"), "a");
        tabs.show(Some(only));

        tabs.close(only);

        assert_eq!(tabs.shown(), None);
    }

    #[test]
    fn a_tab_that_became_the_same_as_another_makes_way_for_it() {
        for (shown, closed, other, shown_after) in [
            (Some("a"), 0, 2, Some("c")),
            (Some("c"), 2, 0, Some("a")),
            (Some("b"), 0, 2, Some("b")),
            (None, 0, 2, None),
        ] {
            let mut tabs = three_tabs(shown);

            tabs.close_for(closed, other);

            assert_eq!(name_on_screen(&tabs), shown_after);
        }
    }

    #[test]
    fn a_tab_is_found_by_the_branch_it_moved_to() {
        let mut tabs = Tabs::new();
        let index = tabs.add(from("first"), "a");

        tabs.replace(index, from("second"), "b");

        assert_eq!(tabs.find(|open| open.from == from("first")), None);
        assert_eq!(tabs.find(|open| open.from == from("second")), Some(index));
    }

    #[test]
    fn a_tab_is_new_until_it_was_on_screen() {
        let mut tabs = three_tabs(Some("a"));

        tabs.mark_unseen(0);
        tabs.mark_unseen(1);
        assert!(!tabs.reviews()[0].is_unseen && tabs.reviews()[1].is_unseen);

        tabs.show(Some(1));
        assert!(!tabs.reviews()[1].is_unseen);
    }

    #[test]
    fn stepping_goes_through_the_inbox() {
        let mut tabs = three_tabs(None);
        let mut seen = Vec::new();
        for step in [
            Step::Next,
            Step::Next,
            Step::Next,
            Step::Next,
            Step::Previous,
        ] {
            tabs.show(tabs.next(step));
            seen.push(name_on_screen(&tabs));
        }

        assert_eq!(seen, [Some("a"), Some("b"), Some("c"), None, Some("c")]);
    }

    #[test]
    fn reviews_together_are_one_tab() {
        let mut tabs = three_tabs(Some("b"));

        tabs.put_together("SHOP-7".into(), &[2, 0]);

        assert_eq!(names(&tabs), ["c", "a", "b"]);
        assert_eq!(name_on_screen(&tabs), Some("b"));
        assert_eq!(tabs.in_strip(), [0..2, 2..3]);

        // It comes back to the last one that was on screen.
        tabs.show(Some(1));
        tabs.show(tabs.next(Step::Next));
        assert_eq!(name_on_screen(&tabs), Some("b"));
        tabs.show(tabs.next(Step::Previous));
        assert_eq!(name_on_screen(&tabs), Some("a"));

        tabs.put_together("SHOP-7".into(), &[2, 1, 2]);
        assert_eq!(names(&tabs), ["c", "b", "a"]);
        assert_eq!(tabs.tab_of(1), 0..3);

        tabs.take_apart(0);
        assert_eq!(tabs.in_strip(), [0..1, 1..2, 2..3]);
        assert_eq!(name_on_screen(&tabs), Some("a"));
    }

    #[test]
    fn the_same_title_does_not_put_other_work_together() {
        let mut tabs = three_tabs(None);
        tabs.add(from("d"), "d");

        tabs.put_together("main".into(), &[0, 1]);
        tabs.put_together("main".into(), &[2, 3]);
        assert_eq!(tabs.in_strip(), [0..2, 2..4]);

        // What moves to another tab leaves nothing alone with a title.
        tabs.put_together("SHOP-7".into(), &[1, 2]);
        assert_eq!(names(&tabs), ["a", "b", "c", "d"]);
        assert_eq!(tabs.in_strip(), [0..1, 1..3, 3..4]);
        assert!(tabs.reviews()[0].together.is_none());

        tabs.close(2);
        assert!(tabs.reviews()[1].together.is_none());
    }

    fn three_tabs(shown: Option<&str>) -> Tabs<&'static str> {
        let mut tabs = Tabs::new();
        for name in ["a", "b", "c"] {
            tabs.add(from(name), name);
        }
        let index = shown.and_then(|name| tabs.find(|open| open.review == name));
        tabs.show(index);
        tabs
    }

    fn names(tabs: &Tabs<&'static str>) -> Vec<&'static str> {
        tabs.reviews().iter().map(|open| open.review).collect()
    }

    fn name_on_screen(tabs: &Tabs<&'static str>) -> Option<&'static str> {
        tabs.shown().map(|shown| tabs.reviews()[shown].review)
    }

    fn from(branch: &str) -> OpenedFrom {
        OpenedFrom {
            folder: PathBuf::from("C:/work"),
            branch: Some(branch.to_owned()),
        }
    }
}
