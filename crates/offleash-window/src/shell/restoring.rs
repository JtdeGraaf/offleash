//! Opens the tabs of the last time again.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::{AsyncApp, Context, Entity};
use offleash_core::database::DatabaseError;
use offleash_core::git::GitError;
use offleash_core::open_tabs::{OpenTabs, SavedTab, SavedTabs, SavedTogether};
use offleash_core::settings::Settings;
use rust_i18n::t;

use crate::background::{BackgroundStore, run_in_background};
use crate::error_text::ErrorText as _;
use crate::review::{Opened, OpenedFrom, Review};
use crate::shell::Shell;

/// Where the open tabs are saved, and what is saved there now.
pub(super) struct RememberedTabs {
    store: BackgroundStore<OpenTabs>,
    saved: SavedTabs,
    /// They could not be opened this time, and get another try the next time.
    not_opened: Vec<SavedTab>,
}

struct FoundTab {
    from: OpenedFrom,
    opened: Opened,
    together: Option<SavedTogether>,
    was_shown: bool,
}

/// What was open the last time, as it is now.
pub(super) struct TabsBefore {
    store: OpenTabs,
    saved: SavedTabs,
    /// A worktree or branch that is gone is left out for good.
    found: Vec<FoundTab>,
    not_opened: Vec<(SavedTab, GitError)>,
}

impl TabsBefore {
    pub(super) async fn read(
        data_folder: Arc<Path>,
        settings: Settings,
        cx: &AsyncApp,
    ) -> Result<Self, DatabaseError> {
        let reading = run_in_background(cx, move || {
            let store = OpenTabs::open(&data_folder)?;
            let saved = store.read()?;
            let (mut found, mut not_opened) = (Vec::new(), Vec::new());
            for (index, tab) in saved.tabs.iter().enumerate() {
                match Opened::find_again(tab.clone(), &settings) {
                    Ok((from, opened)) => found.push(FoundTab {
                        from,
                        opened,
                        together: tab.together.clone(),
                        was_shown: saved.shown == Some(index),
                    }),
                    Err(reason) if tab.is_gone(&reason) => {}
                    Err(reason) => not_opened.push((tab.clone(), reason)),
                }
            }
            Ok(Self {
                found,
                not_opened,
                store,
                saved,
            })
        });
        reading.await
    }
}

impl Shell {
    /// Gives back the review that was on screen.
    pub(super) fn restore_tabs(
        &mut self,
        before: Result<TabsBefore, DatabaseError>,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Review>> {
        cx.notify();
        let before = match before {
            Ok(before) => before,
            Err(error) => {
                let text = t!("window.tabs_not_restored", reason = error.text());
                self.notice = Some(text.to_string().into());
                return None;
            }
        };
        if let Some((_, reason)) = before.not_opened.first() {
            let text = t!("window.tabs_not_restored", reason = reason.text());
            self.notice = Some(text.to_string().into());
        }
        let mut shown = None;
        let mut before_together: Vec<(SavedTogether, Vec<_>)> = Vec::new();
        for found in before.found {
            let FoundTab {
                from,
                opened,
                together,
                was_shown,
            } = found;
            let is_same = |review: &Entity<Review>| review.read(cx).shows(&opened);
            // The user can be faster, or two tabs became the same.
            if self.tabs.find(|open| is_same(&open.review)).is_some() {
                continue;
            }
            let review = self.open(opened, cx);
            self.tabs.add(from, review.clone());
            if let Some(together) = together {
                match before_together.iter_mut().find(|(one, _)| *one == together) {
                    Some((_, reviews)) => reviews.push(review.clone()),
                    None => before_together.push((together, vec![review.clone()])),
                }
            }
            if was_shown {
                shown = Some(review);
            }
        }
        for (together, reviews) in before_together {
            let tabs = reviews.iter();
            let tabs = tabs.filter_map(|review| self.tabs.find(|open| open.review == *review));
            let tabs: Vec<usize> = tabs.collect();
            self.tabs.put_together(together.title.into(), &tabs);
        }
        self.share_lists(cx);
        self.remembered = Some(RememberedTabs {
            store: BackgroundStore::new(before.store, cx),
            saved: before.saved,
            not_opened: before.not_opened.into_iter().map(|(tab, _)| tab).collect(),
        });
        shown
    }

    /// Unless the user or another program already opened something.
    pub(super) fn show_restored(&mut self, review: &Entity<Review>, cx: &mut Context<Self>) {
        let index = self.tabs.find(|open| open.review == *review);
        if self.tabs.shown().is_none() && index.is_some() {
            self.show(index, cx);
        }
    }

    pub(super) fn remember_tabs(&mut self, cx: &mut Context<Self>) {
        let reviews = self.tabs.reviews().iter();
        let mut open = SavedTabs {
            tabs: reviews
                .map(|open| {
                    let review = open.review.read(cx);
                    let together = open.together.as_ref().map(|together| SavedTogether {
                        number: together.number as i64,
                        title: together.title.to_string(),
                    });
                    review.as_saved_tab(together)
                })
                .collect(),
            shown: self.tabs.shown(),
        };
        let Some(remembered) = &mut self.remembered else {
            return;
        };
        open.tabs.extend(remembered.not_opened.iter().cloned());
        if remembered.saved == open {
            return;
        }
        remembered.saved = open.clone();
        // It is saved again at the next change. That is no reason to disturb a review.
        drop(remembered.store.run(move |store| store.save(&open)));
    }
}
