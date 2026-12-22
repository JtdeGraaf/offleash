use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{
    Diff, DiffFile, DiffLinePosition, DiffParseError, DiffSide, DiffSpanHighlight, DiffState,
    DiffTextPosition,
};
use gpui_kit::component::label::Label;
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, CursorStyle, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, transparent_black,
};
use offleash_core::git::{GitError, find_worktree_root, read_changes};
use offleash_core::index::{Index, Place};
use offleash_core::language::Languages;
use rust_i18n::t;
use thiserror::Error;

use crate::comments::Comments;
use crate::peek::{Peek, position_of};

/// Everything a worktree changed since it left its base.
pub struct Review {
    content: Content,
    comments: Entity<Comments>,
    peek: Option<Peek>,
    /// The name under the pointer while Ctrl is down.
    link: Option<(DiffLinePosition, Range<usize>)>,
}

enum Content {
    Message(SharedString),
    Changes(Changes),
}

struct Changes {
    root: PathBuf,
    index: Index,
    diff: Entity<DiffState>,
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
        let reading = cx.background_spawn(async move { read_review(&folder, &base) });
        cx.spawn(async move |review, cx| {
            let result = reading.await;
            review.update(cx, |review, cx| {
                review.content = match result {
                    Ok((_, _, files)) if files.is_empty() => {
                        message(t!("review.empty", base = shown_base))
                    }
                    Ok((root, index, files)) => Content::Changes(Changes {
                        root,
                        index,
                        diff: cx.new(|cx| DiffState::new(files, cx)),
                    }),
                    Err(error) => message(error.text()),
                };
                cx.notify();
            })
        })
        .detach();

        let comments = cx.new(|_| Comments::default());
        cx.observe(&comments, |_, _, cx| cx.notify()).detach();

        Self {
            content: message(t!("review.loading")),
            comments,
            peek: None,
            link: None,
        }
    }

    fn point_at(&mut self, position: Option<&DiffTextPosition>, cx: &mut Context<Self>) {
        let link = position.and_then(|position| self.find_link(position));
        if self.link != link {
            self.link = link;
            cx.notify();
        }
    }

    fn find_link(&self, position: &DiffTextPosition) -> Option<(DiffLinePosition, Range<usize>)> {
        let line = position.position();
        // The index knows the code as it is now, not the removed lines.
        if line.side() != DiffSide::Modified {
            return None;
        }
        let Content::Changes(changes) = &self.content else {
            return None;
        };
        let columns = changes
            .index
            .find_link(line.path(), line.line(), position.offset())?;
        Some((line.clone(), columns))
    }

    fn follow_link(&mut self, position: &DiffTextPosition, cx: &mut Context<Self>) {
        let Content::Changes(changes) = &self.content else {
            return;
        };
        let line = position.position();
        let places = changes
            .index
            .follow_link(line.path(), line.line(), position.offset());
        match places.as_slice() {
            [] => self.peek = Some(Peek::Message(t!("review.no_usages").to_string().into())),
            [place] => self.go_to(place, cx),
            _ => self.peek = Some(Peek::Choice(places)),
        }
        cx.notify();
    }

    fn go_to(&mut self, place: &Place, cx: &mut Context<Self>) {
        let Content::Changes(changes) = &self.content else {
            return;
        };
        let position = position_of(place);
        if changes.diff.read(cx).has_line(&position) {
            changes
                .diff
                .update(cx, |diff, cx| diff.scroll_to_line(position, cx));
            self.peek = None;
        } else {
            self.peek = Some(Peek::at(&changes.root, place, cx));
        }
        cx.notify();
    }

    fn show_code(&self, state: &Entity<DiffState>, cx: &Context<Self>) -> Diff {
        let review = cx.entity();
        let clicked_review = review.clone();
        let link = self.link.iter().map(|(line, columns)| {
            DiffSpanHighlight::new(line.clone(), columns.clone())
                .with_underline()
                .with_foreground(cx.theme().link)
                .with_background(transparent_black())
        });
        Diff::new(state)
            .size_full()
            .span_highlights(link)
            .when(self.link.is_some(), |diff| {
                diff.text_cursor(CursorStyle::PointingHand)
            })
            .on_text_hover(move |position, modifiers, _, cx| {
                let position = position.filter(|_| modifiers.secondary(cx));
                review.update(cx, |review, cx| review.point_at(position, cx));
            })
            .on_text_click(move |position, click, _, cx| {
                if !click.modifiers().secondary(cx) {
                    return false;
                }
                clicked_review.update(cx, |review, cx| review.follow_link(position, cx));
                true
            })
    }

    fn show_peek(&self, peek: &Peek, cx: &Context<Self>) -> AnyElement {
        let (title, body) = match peek {
            Peek::Message(text) => (text.clone(), div().into_any_element()),
            Peek::Choice(places) => (
                t!("review.places", count = places.len()).to_string().into(),
                show_choice(places, cx).into_any_element(),
            ),
            Peek::File(state) => {
                let path = state.read(cx).files()[0].path().clone();
                let code = self.show_code(state, cx).header_visible(false);
                (path, code.into_any_element())
            }
        };
        let close = Button::new("close-peek")
            .ghost()
            .small()
            .icon(IconName::Close)
            .accessibility_label(t!("review.close").to_string())
            .on_click(cx.listener(|review, _, _, cx| {
                review.peek = None;
                cx.notify();
            }));

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .bg(cx.theme().sidebar)
                    .child(Label::new(title))
                    .child(close),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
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
            Content::Changes(changes) => {
                let code = Comments::show_in(&self.comments, self.show_code(&changes.diff, cx), cx);
                let panels = v_resizable("review").child(resizable_panel().child(code));
                page.child(match &self.peek {
                    Some(peek) => panels.child(resizable_panel().child(self.show_peek(peek, cx))),
                    None => panels,
                })
            }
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

fn read_review(folder: &Path, base: &str) -> Result<(PathBuf, Index, Vec<DiffFile>), ReviewError> {
    let root = find_worktree_root(folder)?;
    let files = DiffFile::parse(&read_changes(&root, base)?)?;
    let languages = Languages::load().expect("the built-in language files are valid");
    let index = Index::of_repository(&root, languages)?;
    Ok((root, index, files))
}

fn show_choice(places: &[Place], cx: &Context<Review>) -> impl IntoElement {
    let buttons = places.iter().enumerate().map(|(number, place)| {
        let chosen = place.clone();
        Button::new(number)
            .ghost()
            .small()
            .label(format!("{}:{}", place.path, place.line))
            .on_click(cx.listener(move |review, _, _, cx| review.go_to(&chosen, cx)))
    });
    div()
        .id("places")
        .flex()
        .flex_col()
        .items_start()
        .size_full()
        .p_2()
        .overflow_y_scroll()
        .children(buttons)
}
