//! Pictures as they were and as they are now, and the size of other files without text.

use std::collections::HashMap;
use std::mem::take;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{DiffAnnotation, DiffState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Image, ImageFormat, IntoElement, ObjectFit,
    ParentElement as _, RenderOnce, SharedString, Styled as _, StyledImage as _, Window, div, img,
    prelude::FluentBuilder as _, px, rems,
};
use offleash_core::git::GitError;
use offleash_core::previews::{Preview, PreviewedFile, read_preview};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::comments::BetweenCode;
use crate::error_text::ErrorText as _;
use crate::review::loaded::LoadedReview;

/// How strong the background of a picture is. Both dark and light pictures stand out on it.
const BACKGROUND_STRENGTH: f32 = 0.35;
/// Width and height.
const THUMBNAIL_REMS: (f32, f32) = (9., 6.);
const UNITS: [&str; 4] = ["bytes", "KB", "MB", "GB"];

/// What was read so far, by path. A file is read when it first comes on screen.
#[derive(Default)]
pub(super) struct Previews(HashMap<String, KnownPreview>);

struct KnownPreview {
    /// The change it was read for.
    patch: String,
    /// Null while it is being read for the first time.
    shown: Option<Result<ShownPreview, SharedString>>,
}

struct ShownPreview {
    before: Option<ShownFile>,
    now: Option<ShownFile>,
}

struct ShownFile {
    size: u64,
    /// Null for anything but a picture that can be shown.
    image: Option<Arc<Image>>,
}

impl Previews {
    /// Null while it is being read, and when that failed.
    fn find(&self, path: &str) -> Option<&ShownPreview> {
        self.0.get(path)?.shown.as_ref()?.as_ref().ok()
    }

    /// Pictures stay in memory until they are let go of.
    pub(super) fn forget_all(&mut self, cx: &mut App) {
        for known in take(&mut self.0).into_values() {
            if let Some(Ok(preview)) = known.shown {
                preview.forget(cx);
            }
        }
    }
}

impl ShownPreview {
    fn has_picture(&self) -> bool {
        let mut files = self.before.iter().chain(&self.now);
        files.any(|file| file.image.is_some())
    }

    fn forget(self, cx: &mut App) {
        let files = self.before.into_iter().chain(self.now);
        for image in files.filter_map(|file| file.image) {
            image.remove_asset(cx);
        }
    }
}

impl From<Preview> for ShownPreview {
    fn from(preview: Preview) -> Self {
        let Preview::Files { before, now } = preview;
        Self {
            before: before.map(ShownFile::from),
            now: now.map(ShownFile::from),
        }
    }
}

impl From<PreviewedFile> for ShownFile {
    fn from(file: PreviewedFile) -> Self {
        let image = file.picture.and_then(|picture| {
            let format = image_format(&picture.format)?;
            Some(Arc::new(Image::from_bytes(format, picture.content)))
        });
        Self {
            size: file.size,
            image,
        }
    }
}

/// A changed picture on the start page. A click goes to it.
#[derive(IntoElement)]
pub(super) struct Thumbnail {
    pub(super) review: Entity<LoadedReview>,
    pub(super) path: String,
}

impl RenderOnce for Thumbnail {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { review, path } = self;
        review.update(cx, |review, cx| review.show_thumbnail(path, cx))
    }
}

impl LoadedReview {
    fn show_thumbnail(&mut self, path: String, cx: &mut Context<Self>) -> Button {
        self.read_preview_of(&path, cx);
        let preview = self.previews.find(&path);
        // Of a deleted one there is only the old picture.
        let file = preview.and_then(|preview| preview.now.as_ref().or(preview.before.as_ref()));
        let picture = file.and_then(|file| file.image.clone());
        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
        Button::new(SharedString::from(format!("thumbnail {path}")))
            .ghost()
            .h_auto()
            .p_1()
            .tooltip(path.clone())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(rems(THUMBNAIL_REMS.0))
                    .child(show_box(picture, cx).flex_none().h(rems(THUMBNAIL_REMS.1)))
                    .child(div().w_full().truncate().child(name)),
            )
            .on_click(cx.listener(move |review, _, _, cx| review.show_file_in_group(&path, cx)))
    }

    /// One under the header of every file that is more than text.
    pub(super) fn show_previews_in(
        &self,
        state: &Entity<DiffState>,
        cx: &Context<Self>,
    ) -> Vec<BetweenCode> {
        let paths = state.read(cx).files().iter().map(|file| file.path());
        let previewed = paths.filter(|path| self.live.previewed_paths.contains(path.as_str()));
        previewed
            .map(|path| {
                let (review, path) = (cx.entity(), path.clone());
                let id = SharedString::from(format!("preview {path}"));
                BetweenCode {
                    place: DiffAnnotation::file(id, path.clone()),
                    show: Box::new(move |cx| {
                        review.update(cx, |review, cx| review.show_preview(&path, cx))
                    }),
                }
            })
            .collect()
    }

    fn show_preview(&mut self, path: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        self.read_preview_of(path, cx);
        let height = px(self.live.settings.previews.height as f32);
        let known = self.previews.0.get(path.as_str());
        let content = match known.and_then(|known| known.shown.as_ref()) {
            // As high as a picture, so the code below it stays in place.
            None => div().h(height),
            Some(Err(reason)) => div().child(reason.clone()),
            Some(Ok(preview)) => {
                let before = preview.before.as_ref();
                let now = preview.now.as_ref();
                div()
                    .flex()
                    .gap_4()
                    .when(preview.has_picture(), |files| files.h(height))
                    .children(before.map(|file| show_file(&t!("preview.before"), file, cx)))
                    .children(now.map(|file| show_file(&t!("preview.now"), file, cx)))
            }
        };
        let is_on_disk = self.is_live()
            && self
                .previews
                .find(path)
                .is_some_and(|one| one.now.is_some());
        let file = self.live.source.root.join(path.as_str());
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .px_4()
            .py_2()
            .font_family(cx.theme().font_family.clone())
            .child(content.w_full())
            .children(is_on_disk.then(|| show_in_folder(path, file)))
            .into_any_element()
    }

    /// Reads it again after it changed. Until then the last one stays on screen.
    pub(super) fn read_preview_of(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(change) = self.live.find_change(path) else {
            return;
        };
        match self.previews.0.get_mut(path) {
            Some(known) if known.patch == change.patch => return,
            Some(known) => known.patch.clone_from(&change.patch),
            None => {
                let known = KnownPreview {
                    patch: change.patch.clone(),
                    shown: None,
                };
                self.previews.0.insert(path.to_owned(), known);
            }
        }
        let (source, change) = (self.live.source.clone(), change.clone());
        let settings = self.live.settings.previews.clone();
        cx.spawn(async move |review, cx| {
            let work = move || {
                let read = read_preview(&source.root, &source.version, &change, &settings);
                (change, read)
            };
            let (change, read) = run_in_background(cx, work).await;
            // The review can be closed by now.
            let _ = review.update(cx, |review, cx| {
                review.take_over_preview(&change.path, &change.patch, read, cx);
            });
        })
        .detach();
    }

    fn take_over_preview(
        &mut self,
        path: &str,
        patch: &str,
        read: Result<Preview, GitError>,
        cx: &mut Context<Self>,
    ) {
        let known = self.previews.0.get_mut(path);
        // It can have changed again in the meantime.
        let Some(known) = known.filter(|known| known.patch == patch) else {
            return;
        };
        let shown = match read {
            Ok(preview) => Ok(ShownPreview::from(preview)),
            Err(error) => {
                let text = t!("preview.not_read", reason = error.text());
                Err(text.to_string().into())
            }
        };
        if let Some(Ok(earlier)) = known.shown.replace(shown) {
            earlier.forget(cx);
        }
        cx.notify();
    }
}

fn show_file(title: &str, file: &ShownFile, cx: &App) -> Div {
    let quiet = cx.theme().muted_foreground;
    let picture = file.image.clone();
    let picture = picture.map(|image| show_box(Some(image), cx).flex_1().min_h_0());
    let heading = format!("{title} · {}", text_for_size(file.size));
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(div().text_color(quiet).child(heading))
        .children(picture)
}

/// Null while the picture is being read.
fn show_box(image: Option<Arc<Image>>, cx: &App) -> Div {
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
                .children(image.map(show_picture)),
        )
}

/// As large as fits, and never larger than it is.
fn show_picture(image: Arc<Image>) -> impl IntoElement {
    img(image)
        .max_w_full()
        .max_h_full()
        .object_fit(ObjectFit::Contain)
        .with_fallback(|| {
            let text = t!("preview.not_a_picture").to_string();
            div().child(text).into_any_element()
        })
}

fn show_in_folder(path: &str, file: PathBuf) -> Button {
    Button::new(SharedString::from(format!("show in folder {path}")))
        .link()
        .xsmall()
        .label(t!("preview.show_in_folder").to_string())
        .on_click(move |_, _, cx| cx.reveal_path(&file))
}

/// Null for a kind of picture that can't be shown.
fn image_format(name: &str) -> Option<ImageFormat> {
    Some(match name {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        "svg" => ImageFormat::Svg,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        _ => return None,
    })
}

fn text_for_size(bytes: u64) -> String {
    let steps = (1..UNITS.len()).take_while(|step| bytes >= 1000_u64.pow(*step as u32));
    let step = steps.last().unwrap_or(0);
    let size = bytes as f64 / 1000_f64.powi(step as i32);
    let decimals = usize::from(step > 0 && size < 9.95);
    format!("{size:.decimals$} {}", UNITS[step])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short() {
        for (bytes, text) in [
            (0, "0 bytes"),
            (999, "999 bytes"),
            (1_500, "1.5 KB"),
            (64_200, "64 KB"),
            (2_500_000, "2.5 MB"),
            (7_000_000_000_000, "7000 GB"),
        ] {
            assert_eq!(text_for_size(bytes), text);
        }
    }
}
