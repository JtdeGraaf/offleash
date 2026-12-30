//! Several reviews in one tab, such as the backend and the frontend of one ticket. Each keeps its own comments, agent and
//! marks. They share the list beside the code.

use gpui_kit::{Context, SharedString};
use offleash_core::inbox::{Worktree, title_together};

use crate::review::{Opened, OpenedFrom};
use crate::shell::Shell;
use crate::shell::tab_strip::tell_apart;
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
        for tab in self.tabs.in_strip() {
            let reviews = self.tabs.reviews()[tab.clone()].iter();
            let names = tell_apart(reviews.clone().map(|open| {
                let review = open.review.read(cx);
                (review.repository().clone(), review.name().clone())
            }));
            let read = reviews.zip(names).filter_map(|(open, name)| {
                let (listed, side_panel) = open.review.read(cx).list(cx)?;
                Some((open.review.clone(), name, listed, side_panel))
            });
            let read: Vec<_> = read.collect();
            if tab.len() == 1 {
                for (review, _, listed, panel) in read {
                    let panel = panel.read(cx);
                    // It was together with others before.
                    if panel.has_more_reviews() {
                        let own = SidePanel::open(listed, panel.file_list(), cx);
                        review.update(cx, |review, cx| review.set_side_panel(own, cx));
                    }
                }
                continue;
            }
            let shared = read
                .iter()
                .find(|(.., panel)| panel.read(cx).has_more_reviews());
            let Some((_, _, _, shared)) = shared.or(read.first()).cloned() else {
                continue;
            };
            let listed = read
                .iter()
                .map(|(_, name, listed, _)| (name.clone(), listed.clone()));
            let listed: Vec<_> = listed.collect();
            shared.update(cx, |panel, cx| panel.show_reviews(&listed, cx));
            for (review, _, _, panel) in &read {
                if *panel != shared {
                    let shared = shared.clone();
                    review.update(cx, |review, cx| review.set_side_panel(shared, cx));
                }
            }
        }
    }
}
