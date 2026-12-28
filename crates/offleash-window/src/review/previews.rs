//! What files show besides their lines: pictures, what changed in a scene, and the size of other files without text.

use std::collections::HashMap;
use std::mem::take;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{DiffAnnotation, DiffState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Image, ImageFormat, Img, IntoElement, ObjectFit,
    ParentElement as _, RenderOnce, SharedString, Styled as _, StyledImage as _, Window, div, img,
    prelude::FluentBuilder as _, px, rems,
};
use offleash_core::git::GitError;
use offleash_core::previews::{
    PartChange, Preview, PreviewedFile, has_preview, has_tree, read_preview,
};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::comments::BetweenCode;
use crate::error_text::ErrorText as _;
use crate::review::enlarging::LargePicture;
use crate::review::loaded::LoadedReview;
use crate::review::parts::show_parts;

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

enum ShownPreview {
    Files(ShownFiles),
    /// Null when the file can't be read.
    Tree(Option<Vec<PartChange>>),
}

struct ShownFiles {
    before: Option<ShownFile>,
    now: Option<ShownFile>,
}

struct ShownFile {
    size: u64,
    /// Null for anything but a picture that can be shown.
    image: Option<Arc<Image>>,
}

impl Previews {
    /// Null while it is being read, when that failed, and for a file with parts.
    fn find_files(&self, path: &str) -> Option<&ShownFiles> {
        match self.0.get(path)?.shown.as_ref()?.as_ref().ok()? {
            ShownPreview::Files(files) => Some(files),
            ShownPreview::Tree(_) => None,
        }
    }

    /// Before and now, with a title. Empty for anything but a picture.
    pub(super) fn sides_of(&self, path: &str) -> Vec<(String, Arc<Image>)> {
        let Some(files) = self.find_files(path) else {
            return Vec::new();
        };
        let sides = [
            (t!("preview.before"), &files.before),
            (t!("preview.now"), &files.now),
        ];
        let sides = sides.into_iter().filter_map(|(title, file)| {
            let file = file.as_ref()?;
            Some((heading_of(&title, file), file.image.clone()?))
        });
        sides.collect()
    }

    /// Pictures stay in memory until they are let go of.
    pub(super) fn forget_all(&mut self, cx: &mut App) {
        for known in take(&mut self.0).into_values() {
            if let Some(Ok(ShownPreview::Files(files))) = known.shown {
                files.forget(cx);
            }
        }
    }
}

impl ShownFiles {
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
        match preview {
            Preview::Files { before, now } => Self::Files(ShownFiles {
                before: before.map(ShownFile::from),
                now: now.map(ShownFile::from),
            }),
            Preview::Tree(changes) => Self::Tree(changes),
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
        let files = self.previews.find_files(&path);
        // Of a deleted one there is only the old picture.
        let file = files.and_then(|files| files.now.as_ref().or(files.before.as_ref()));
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
        let previewed = paths.filter(|path| {
            self.live.previewed_paths.contains(path.as_str()) || self.has_page_code(path)
        });
        // The parts tell about the whole change, so they don't fit with only the new lines.
        let previewed = previewed.filter(|path| {
            let has_tree = has_tree(path, &self.live.settings.previews);
            !has_tree || self.live.only_new_on_page(path).is_none()
        });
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
        let pages = self.has_page_code(path).then(|| {
            Button::new(SharedString::from(format!("pages of {path}")))
                .link()
                .xsmall()
                .label(t!("pages.from_code").to_string())
                .on_click(cx.listener(|review, _, _, cx| review.show_overview(cx)))
        });
        let rendering = self.show_rendering(path, cx);
        let change = self.live.find_change(path);
        let has_more = change.is_some_and(|one| has_preview(one, &self.live.settings.previews));
        let content = has_more.then(|| self.show_content(path, cx));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .px_4()
            .py_2()
            .font_family(cx.theme().font_family.clone())
            // Else it is as wide as the code.
            .children(pages.map(|link| div().flex().child(link)))
            .children(rendering)
            .children(content)
            .into_any_element()
    }

    fn show_content(&mut self, path: &SharedString, cx: &mut Context<Self>) -> Div {
        self.read_preview_of(path, cx);
        let settings = &self.live.settings.previews;
        let height = px(settings.height as f32);
        let known = self.previews.0.get(path.as_str());
        let content = match known.and_then(|known| known.shown.as_ref()) {
            None if has_tree(path, settings) => div(),
            // As high as a picture, so the code below it stays in place.
            None => div().h(height),
            Some(Err(reason)) => div().child(reason.clone()),
            Some(Ok(ShownPreview::Tree(None))) => div().child(t!("preview.no_parts").to_string()),
            Some(Ok(ShownPreview::Tree(Some(parts)))) => {
                show_parts(path, parts, settings.most_parts, cx)
            }
            Some(Ok(ShownPreview::Files(files))) => {
                let before = files.before.as_ref();
                let now = files.now.as_ref();
                div()
                    .flex()
                    .gap_4()
                    .when(files.has_picture(), |shown| shown.h(height))
                    .children(before.map(|file| show_file(&t!("preview.before"), file, cx)))
                    .children(now.map(|file| show_file(&t!("preview.now"), file, cx)))
            }
        };
        let files = self.previews.find_files(path);
        let is_on_disk = self.is_live() && files.is_some_and(|files| files.now.is_some());
        let file = self.live.source.root.join(path.as_str());
        let content = content.w_full();
        let content = if files.is_some_and(ShownFiles::has_picture) {
            let large = LargePicture::File(path.clone());
            self.show_clickable(content, large, cx).into_any_element()
        } else {
            content.into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .child(content)
            .children(is_on_disk.then(|| show_in_folder(path, file)))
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
        if let Some(Ok(ShownPreview::Files(earlier))) = known.shown.replace(shown) {
            earlier.forget(cx);
        }
        cx.notify();
    }
}

fn show_file(title: &str, file: &ShownFile, cx: &App) -> Div {
    let quiet = cx.theme().muted_foreground;
    let picture = file.image.clone();
    let picture = picture.map(|image| show_box(Some(image), cx).flex_1().min_h_0());
    let heading = heading_of(title, file);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(div().text_color(quiet).child(heading))
        .children(picture)
}

fn heading_of(title: &str, file: &ShownFile) -> String {
    format!("{title} · {}", text_for_size(file.size))
}

/// A picture as high as its place, with a title above it.
pub(super) fn show_side(title: String, picture: Div, cx: &App) -> Div {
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

/// Null while the picture is being read.
pub(super) fn show_box(image: Option<Arc<Image>>, cx: &App) -> Div {
    show_around(image.map(show_picture), cx)
}

/// Also makes a picture larger than it is.
pub(super) fn show_large_box(image: Arc<Image>, cx: &App) -> Div {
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
