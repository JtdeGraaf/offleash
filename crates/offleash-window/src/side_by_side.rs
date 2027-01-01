//! Pictures of before and now, next to each other.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _};
use gpui_kit::{
    App, ClickEvent, DevicePixels, Div, Hsla, Image, ImageFormat, Img, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, Pixels, SharedString, Size, Stateful,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, img, px,
};
use offleash_core::comments::Side;
use offleash_core::previews::{Picture, Rendered};
use offleash_core::running::progress::Sides;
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
    titles: Sides<String>,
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
            titles: Sides {
                before: t!("preview.before").into_owned(),
                now: t!("preview.now").into_owned(),
            },
        }
    }
}

impl Pictures {
    pub fn with_titles(self, titles: Sides<String>) -> Self {
        Self { titles, ..self }
    }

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
        let title = |title: &str, image: &Option<Arc<Image>>| {
            image.clone().map(|image| (title.to_owned(), image))
        };
        let sides = if self.looks_the_same {
            [None, title(&t!("rendering.same"), &self.now)]
        } else {
            let before = title(&self.titles.before, &self.before);
            [before, title(&self.titles.now, &self.now)]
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

/// To choose which version to see. Null stands for both.
pub fn show_sides(
    only: Option<Side>,
    on_choose: impl Fn(&Option<Side>, &mut Window, &mut App) + 'static,
) -> ButtonGroup {
    let choices = [
        ("only before", t!("preview.before"), Some(Side::Old)),
        ("both", t!("preview.both"), None),
        ("only now", t!("preview.now"), Some(Side::New)),
    ];
    let to_choose = choices.each_ref().map(|(_, _, choice)| *choice);
    let buttons = choices.map(|(id, text, choice)| {
        let button = Button::new(id).label(text.to_string());
        button.selected(choice == only)
    });
    ButtonGroup::new("sides")
        .outline()
        .xsmall()
        .children(buttons)
        .on_click(move |clicked: &Vec<usize>, window, cx| {
            if let Some(choice) = clicked.first() {
                on_choose(&to_choose[*choice], window, cx);
            }
        })
}

/// Whether two pictures of this size are larger below each other than beside each other.
pub fn is_larger_below(place: Size<Pixels>, picture: Size<DevicePixels>) -> bool {
    let (wide, high) = (f32::from(place.width), f32::from(place.height));
    let (width, height) = (i32::from(picture.width), i32::from(picture.height));
    let scale = |wide: f32, high: f32| (wide / width as f32).min(high / height as f32);
    scale(wide, high / 2.) > scale(wide / 2., high)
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

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::*;

    #[test]
    fn wide_pictures_go_below_each_other_when_there_is_height() {
        let wide = size(DevicePixels(1280), DevicePixels(720));
        let high = size(DevicePixels(400), DevicePixels(800));

        assert!(is_larger_below(size(px(1140.), px(940.)), wide));
        assert!(!is_larger_below(size(px(1900.), px(700.)), wide));
        assert!(!is_larger_below(size(px(1140.), px(940.)), high));
        // Before it is drawn.
        assert!(!is_larger_below(Size::default(), wide));
    }
}
