//! Pictures of before and now, next to each other.

use std::borrow::Cow;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, ClickEvent, Div, Hsla, Image, ImageFormat, Img, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, Pixels, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Window, div, img, px,
};
use offleash_core::previews::{Picture, Rendered};
use rust_i18n::t;

/// How strong the background of a picture is. Both dark and light pictures stand out on it.
const BACKGROUND_STRENGTH: f32 = 0.35;
/// In pixels of the screen. It stands out on light and dark pictures.
const RING: f32 = 30.;
/// Of its inside, while no button is down.
pub const RING_OPACITY: f32 = 0.25;

pub struct Pictures {
    before: Option<Arc<Image>>,
    now: Option<Arc<Image>>,
    pub looks_the_same: bool,
}

impl From<Rendered> for Pictures {
    fn from(rendered: Rendered) -> Self {
        let looks_the_same = rendered.looks_the_same();
        let as_image = |picture: Picture| {
            let image = Image::from_bytes(ImageFormat::Png, picture.content);
            Arc::new(image)
        };
        Self {
            looks_the_same,
            before: rendered.before.map(as_image),
            now: rendered.now.map(as_image),
        }
    }
}

impl Pictures {
    pub fn forget(self, cx: &mut App) {
        for image in self.before.into_iter().chain(self.now) {
            image.remove_asset(cx);
        }
    }

    /// Next to each other, or only one when nothing changed.
    pub fn show(&self, height: Pixels, cx: &App) -> Div {
        let sides = self.sides().into_iter();
        let sides = sides.map(|(title, image)| show_side(title, show_box(Some(image), cx), cx));
        div().flex().gap_4().w_full().h(height).children(sides)
    }

    /// With their titles.
    pub fn sides(&self) -> Vec<(String, Arc<Image>)> {
        let title = |title: Cow<str>, image: &Option<Arc<Image>>| {
            image.clone().map(|image| (title.into_owned(), image))
        };
        let sides = if self.looks_the_same {
            [None, title(t!("rendering.same"), &self.now)]
        } else {
            let before = title(t!("preview.before"), &self.before);
            [before, title(t!("preview.now"), &self.now)]
        };
        sides.into_iter().flatten().collect()
    }
}

/// A picture as high as its place, with a title above it.
pub fn show_side(title: String, picture: Div, cx: &App) -> Div {
    let title = div().text_color(cx.theme().muted_foreground).child(title);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(title)
        .child(picture.flex_1().min_h_0())
}

/// Where the mouse is, or would be in the other version. Its middle is the spot itself.
pub fn show_ring(color: Hsla, opacity: f32) -> Div {
    div()
        .absolute()
        .left(px(-RING / 2.))
        .top(px(-RING / 2.))
        .size(px(RING))
        .rounded_full()
        .border_2()
        .border_color(color)
        .bg(color.opacity(opacity))
}

/// Makes a small picture one to click on. `id` tells it from the others.
pub fn show_clickable(
    id: &str,
    small: Div,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("enlarge {id}")))
        .w_full()
        .cursor_pointer()
        .on_click(on_click)
        .child(small)
}

/// Null while the picture is being read.
pub fn show_box(image: Option<Arc<Image>>, cx: &App) -> Div {
    show_around(image.map(show_picture), cx)
}

/// Also makes a picture larger than it is.
pub fn show_large_box(image: Arc<Image>, cx: &App) -> Div {
    show_around(Some(show_picture(image).size_full()), cx)
}

fn show_around(picture: Option<Img>, cx: &App) -> Div {
    let background = cx.theme().muted_foreground.opacity(BACKGROUND_STRENGTH);
    div()
        .relative()
        .rounded(cx.theme().radius)
        .bg(background)
        // On its own layer the picture can't make its box larger.
        .child(
            div()
                .absolute()
                .inset_2()
                .flex()
                .items_center()
                .justify_center()
                .children(picture),
        )
}

/// As large as fits, and never larger than it is.
fn show_picture(image: Arc<Image>) -> Img {
    img(image)
        .max_w_full()
        .max_h_full()
        .object_fit(ObjectFit::Contain)
        .with_fallback(|| {
            let text = t!("preview.not_a_picture").to_string();
            div().child(text).into_any_element()
        })
}
