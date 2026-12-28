//! A picture as large as fits, over the page it was clicked on.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};
use rust_i18n::t;

use crate::review::loaded::LoadedReview;
use crate::review::previews::{show_large_box, show_side};

/// Which picture, so a new one takes its place when the file changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LargePicture {
    /// The file itself, by its path.
    File(SharedString),
    /// What another program made of it.
    Rendering(SharedString),
}

impl LargePicture {
    fn path(&self) -> &SharedString {
        match self {
            Self::File(path) | Self::Rendering(path) => path,
        }
    }
}

impl LoadedReview {
    /// Makes a small picture one to click on.
    pub(super) fn show_clickable(
        &self,
        small: Div,
        large: LargePicture,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .id(SharedString::from(format!("enlarge {large:?}")))
            .w_full()
            .cursor_pointer()
            .on_click(cx.listener(move |review, _, _, cx| {
                review.large = Some(large.clone());
                cx.notify();
            }))
            .child(small)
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
            LargePicture::Rendering(path) => self.rendered.sides_of(path),
        };
        if sides.is_empty() {
            return None;
        }
        let sides = sides
            .into_iter()
            .map(|(title, image)| show_side(title, show_large_box(image, cx), cx));
        let close = Button::new("close large picture")
            .ghost()
            .small()
            .icon(IconName::Close)
            .tooltip(t!("preview.close").to_string())
            .accessibility_label(t!("preview.close").to_string())
            .on_click(cx.listener(|review, _, _, cx| {
                review.close_large(cx);
            }));
        let name = div().flex_1().min_w_0().truncate();
        let name = name.child(large.path().clone());
        let heading = div().flex().flex_none().items_center();
        let over = div().absolute().inset_0().occlude().flex().flex_col();
        Some(
            over.gap_2()
                .p_4()
                .text_sm()
                .bg(cx.theme().background)
                .child(heading.child(name).child(close))
                .child(div().flex().flex_1().min_h_0().gap_4().children(sides)),
        )
    }
}
