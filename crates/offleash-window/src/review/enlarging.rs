//! A picture as large as fits, over the page it was clicked on.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div,
};
use rust_i18n::t;

use crate::live_file::{Closed, LiveFileView};
use crate::review::loaded::LoadedReview;
use crate::side_by_side::{show_large_box, show_side};

/// Which picture, so a new one takes its place when the file changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LargePicture {
    /// The file itself, by its path.
    File(SharedString),
    /// What another program made of it.
    Rendering(SharedString),
    /// The programs themselves with a title, for the user to try. They stop when this is gone.
    Live(SharedString, Entity<LiveFileView>),
}

impl LargePicture {
    fn title(&self) -> &SharedString {
        match self {
            Self::File(title) | Self::Rendering(title) | Self::Live(title, _) => title,
        }
    }
}

impl LoadedReview {
    pub(super) fn enlarge(&mut self, picture: LargePicture, cx: &mut Context<Self>) {
        self.large = Some(picture);
        cx.notify();
    }

    /// Whether the user tries a file, so what is under it doesn't have to be drawn.
    pub(super) fn is_trying(&self) -> bool {
        matches!(self.large, Some(LargePicture::Live(..)))
    }

    pub(super) fn try_file(&mut self, view: &Entity<LiveFileView>, cx: &mut Context<Self>) {
        let (title, about) = (view.read(cx).title(), view.read(cx).file());
        let comments = self.comments().clone();
        view.update(cx, |view, _| {
            view.set_on_comment(move |text, window, cx| {
                comments.update(cx, |comments, cx| {
                    comments.start_with_text(about.clone(), text, window, cx);
                });
            });
        });
        cx.subscribe(view, |review, _, _: &Closed, cx| {
            review.close_large(cx);
        })
        .detach();
        self.enlarge(LargePicture::Live(title, view.clone()), cx);
    }

    /// It goes on with the code from before, until the user wants something else.
    pub(super) fn tell_tried_file(&self, cx: &mut Context<Self>) {
        if let Some(LargePicture::Live(_, view)) = &self.large {
            view.update(cx, LiveFileView::tell_code_changed);
        }
    }

    /// False when there was none.
    pub(super) fn close_large(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.large.take().is_some()
    }

    /// Null when no picture is large, or it is gone.
    pub(super) fn show_large(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let large = self.large.as_ref()?;
        let sides = match large {
            LargePicture::File(path) => self.previews.sides_of(path),
            LargePicture::Rendering(path) => self.rendered.read(cx).sides_of(path),
            LargePicture::Live(..) => Vec::new(),
        };
        let content = div().flex().flex_1().min_h_0().gap_4();
        let content = match large {
            LargePicture::Live(_, view) => content.child(view.clone()),
            _ if sides.is_empty() => return None,
            _ => {
                let sides = sides.into_iter();
                content.children(
                    sides.map(|(title, image)| show_side(title, show_large_box(image, cx), cx)),
                )
            }
        };
        let text = match large {
            LargePicture::Live(..) => t!("preview.stop"),
            LargePicture::File(_) | LargePicture::Rendering(_) => t!("preview.close"),
        };
        let close = Button::new("close large picture")
            .ghost()
            .small()
            .icon(IconName::Close)
            .tooltip(text.to_string())
            .accessibility_label(text.to_string())
            .on_click(cx.listener(|review, _, _, cx| {
                review.close_large(cx);
            }));
        let name = div().flex_1().min_w_0().truncate();
        let name = name.child(large.title().clone());
        let heading = div().flex().flex_none().items_center();
        let over = div().absolute().inset_0().occlude().flex().flex_col();
        Some(
            over.gap_2()
                .p_4()
                .text_sm()
                .bg(cx.theme().background)
                .child(heading.child(name).child(close))
                .child(content),
        )
    }
}
