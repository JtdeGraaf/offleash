//! Which reviews are open, and which one is on screen.

use std::path::PathBuf;

use crate::review::Step;

/// The worktree a review is about. With another branch checked out it is about something else.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OpenedFrom {
    pub folder: PathBuf,
    pub branch: Option<String>,
}

pub struct OpenReview<Review> {
    pub from: OpenedFrom,
    pub review: Review,
    /// An AI tool opened it while the user was reading something else.
    pub is_unseen: bool,
}

pub struct Tabs<Review> {
    reviews: Vec<OpenReview<Review>>,
    /// Null for the inbox.
    shown: Option<usize>,
}

impl<Review> Tabs<Review> {
    pub fn new() -> Self {
        Self {
            reviews: Vec::new(),
            shown: None,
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
        if let Some(shown) = shown {
            self.reviews[shown].is_unseen = false;
        }
    }

    pub fn mark_unseen(&mut self, index: usize) {
        self.reviews[index].is_unseen = self.shown != Some(index);
    }

    /// When it was on screen, the one that takes its place is next, or else the one before it, or else the inbox.
    pub fn close(&mut self, index: usize) {
        self.reviews.remove(index);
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
        let tabs = self.reviews.len() + 1;
        let shown = self.shown.map_or(0, |shown| shown + 1);
        let next = match step {
            Step::Next => (shown + 1) % tabs,
            Step::Previous => (shown + tabs - 1) % tabs,
        };
        next.checked_sub(1)
    }
}

#[cfg(test)]
mod tests {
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
