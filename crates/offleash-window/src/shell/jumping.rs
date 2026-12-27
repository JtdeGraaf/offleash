//! To the next review with an answer or a question for the user.

use std::path::{Path, PathBuf};

use gpui_kit::Context;
use offleash_core::comments::{CommentStore, WorktreeKey};
use offleash_core::inbox::{Worktree, find_worktree};
use offleash_core::settings::SettingsFile;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::review::Opened;
use crate::shell::Shell;

impl Shell {
    pub(super) fn show_next_for_user(&mut self, cx: &mut Context<Self>) {
        let shown = self.tabs.shown();
        let current = shown.map(|shown| self.tabs.reviews()[shown].from.folder.clone());
        let data_folder = self.data_folder.clone();
        let finding = run_in_background(cx, move || find_next(&data_folder, current));
        cx.spawn(async move |shell, cx| {
            let found = finding.await;
            // The window can be closed in the meantime.
            let _ = shell.update(cx, |shell, cx| match found {
                Ok(Some(worktree)) => {
                    let opened = Opened::from(&worktree);
                    shell.open_asked(&worktree, opened, false, false, cx);
                }
                Ok(None) => shell.tell(t!("window.nobody_waits").to_string(), cx),
                Err(reason) => {
                    shell.tell(t!("window.not_shown", reason = reason).to_string(), cx);
                }
            });
        })
        .detach();
    }

    fn tell(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        cx.notify();
    }
}

/// The reason is for the reader.
fn find_next(data_folder: &Path, current: Option<PathBuf>) -> Result<Option<Worktree>, String> {
    let settings = SettingsFile::in_folder(data_folder).read();
    let settings = settings.map_err(|error| error.text())?;
    let comments = CommentStore::open(data_folder).map_err(|error| error.text())?;
    let current = current.and_then(|folder| WorktreeKey::find(&folder));
    let next = comments.next_for_user(current.as_ref());
    let Some(next) = next.map_err(|error| error.text())? else {
        return Ok(None);
    };
    let worktree = find_worktree(next.folder(), &settings);
    worktree.map(Some).map_err(|error| error.text())
}
