//! Several reviews in one tab, such as the backend and the frontend of one ticket. Each keeps its own comments, agent and
//! marks. They share the list beside the code.

use gpui_kit::{Context, Entity, SharedString};
use offleash_core::inbox::{Worktree, title_together};

use crate::review::{Opened, OpenedFrom, Review};
use crate::shell::Shell;
use crate::shell::tab_strip::tell_apart;
use crate::shell::tabs::OpenReview;
use crate::side_panel::SidePanel;

impl Shell {
    /// Opens what is not open yet, and shows the first one.
    pub(super) fn open_together(
        &mut self,
        title: SharedString,
        worktrees: &[Worktree],
        cx: &mut Context<Self>,
    ) {
        let opened = worktrees.iter();
        let opened: Vec<usize> = opened.map(|one| self.find_or_open(one, cx)).collect();
        self.put_together(title, &opened, opened.first().copied(), cx);
    }

    /// For an agent that worked in all of these. The first one is open already.
    pub(super) fn join_asked(
        &mut self,
        worktrees: &[Worktree],
        is_reading: bool,
        cx: &mut Context<Self>,
    ) {
        let first = OpenedFrom::from(&worktrees[0]);
        let first = self.tabs.find(|open| open.from == first);
        let others = worktrees[1..]
            .iter()
            .map(|worktree| self.find_or_open(worktree, cx));
        let tabs: Vec<usize> = first
            .into_iter()
            .chain(others.collect::<Vec<_>>())
            .collect();
        let shown = first.filter(|_| !is_reading);
        self.put_together(title_together(worktrees).into(), &tabs, shown, cx);
    }

    fn find_or_open(&mut self, worktree: &Worktree, cx: &mut Context<Self>) -> usize {
        let from = OpenedFrom::from(worktree);
        if let Some(open) = self.tabs.find(|open| open.from == from) {
            return open;
        }
        let last_choice = self.last_choices.get(&from).cloned();
        let opened = last_choice.unwrap_or_else(|| Opened::from(worktree));
        let review = self.open(opened, cx);
        self.tabs.add(from, review)
    }

    /// Shows `shown` afterwards, or else what was on screen.
    pub(super) fn put_together(
        &mut self,
        title: SharedString,
        tabs: &[usize],
        shown: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let shown = shown.or(self.tabs.shown());
        let review = shown.map(|shown| self.tabs.reviews()[shown].review.clone());
        self.tabs.put_together(title, tabs);
        self.share_lists(cx);
        let shown = review.and_then(|review| self.tabs.find(|open| open.review == review));
        self.show(shown, cx);
    }

    /// Each one in a tab of its own again.
    pub(super) fn take_apart(&mut self, index: usize, cx: &mut Context<Self>) {
        self.tabs.take_apart(index);
        self.share_lists(cx);
        self.show(self.tabs.shown(), cx);
    }

    /// Gives the reviews of each tab one list. A review that is still being read comes in it later.
    pub(super) fn share_lists(&mut self, cx: &mut Context<Self>) {
        let mut before = std::mem::take(&mut self.shared_lists);
        for tab in self.tabs.in_strip() {
            let reviews = &self.tabs.reviews()[tab];
            let Some(together) = &reviews[0].together else {
                share_list(reviews, None, cx);
                continue;
            };
            let names = tell_apart(reviews.iter().map(|open| {
                let review = open.review.read(cx);
                (review.repository().clone(), review.name().clone())
            }));
            let read = reviews.iter().zip(names).filter_map(|(open, name)| {
                let (listed, _) = open.review.read(cx).list(cx)?;
                Some((name, listed))
            });
            let read: Vec<_> = read.collect();
            let known = before.remove(&together.number);
            let list = match (known, read.first()) {
                (Some(list), _) => list,
                (None, Some((_, first))) => SidePanel::open(first.clone(), cx),
                (None, None) => continue,
            };
            list.update(cx, |list, cx| list.show_reviews(&read, cx));
            share_list(reviews, Some(&list), cx);
            self.shared_lists.insert(together.number, list);
        }
    }
}

/// Null gives each review its own list.
fn share_list(
    reviews: &[OpenReview<Entity<Review>>],
    shared: Option<&Entity<SidePanel>>,
    cx: &mut Context<Shell>,
) {
    for open in reviews {
        let shown = open.review.read(cx).list(cx);
        if shown.is_some_and(|(_, list)| list.as_ref() != shared) {
            let review = open.review.clone();
            review.update(cx, |review, cx| review.share_list(shared.cloned(), cx));
        }
    }
}
