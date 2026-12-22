use std::path::{Path, PathBuf};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::diff::{Diff, DiffFile, DiffParseError, DiffState};
use gpui_kit::component::label::Label;
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div,
};
use offleash_core::git::{GitError, read_changes};
use rust_i18n::t;
use thiserror::Error;

/// Everything a worktree changed since it left its base.
pub struct Review {
    content: Content,
}

enum Content {
    Message(SharedString),
    Changes(Entity<DiffState>),
}

#[derive(Debug, Error)]
enum ReviewError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    NotUnderstood(#[from] DiffParseError),
}

impl Review {
    pub fn open(folder: PathBuf, base: String, cx: &mut Context<Self>) -> Self {
        let shown_base = base.clone();
        let reading = cx.background_spawn(async move { read_files(&folder, &base) });
        cx.spawn(async move |review, cx| {
            let files = reading.await;
            review.update(cx, |review, cx| {
                review.content = match files {
                    Ok(files) if files.is_empty() => message(t!("review.empty", base = shown_base)),
                    Ok(files) => Content::Changes(cx.new(|cx| DiffState::new(files, cx))),
                    Err(error) => message(error.text()),
                };
                cx.notify();
            })
        })
        .detach();

        Self {
            content: message(t!("review.loading")),
        }
    }
}

impl Render for Review {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);
        match &self.content {
            Content::Message(text) => page
                .items_center()
                .justify_center()
                .child(Label::new(text.clone())),
            Content::Changes(state) => page.child(Diff::new(state).size_full()),
        }
    }
}

impl ReviewError {
    fn text(&self) -> String {
        match self {
            Self::Git(GitError::NotStarted(reason)) => {
                t!("review.git_not_started", reason = reason).to_string()
            }
            Self::Git(error) => t!("review.git_failed", reason = error).to_string(),
            Self::NotUnderstood(error) => t!(
                "review.not_understood",
                line = error.line(),
                reason = error.message()
            )
            .to_string(),
        }
    }
}

fn message(text: impl Into<String>) -> Content {
    Content::Message(SharedString::from(text.into()))
}

fn read_files(folder: &Path, base: &str) -> Result<Vec<DiffFile>, ReviewError> {
    let patch = read_changes(folder, base)?;
    Ok(DiffFile::parse(&patch)?)
}
