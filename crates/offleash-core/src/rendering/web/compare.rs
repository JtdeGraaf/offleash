//! Finds where two pictures of a page start to differ, and keeps the part that shows it.

use std::io::Cursor;

use png::{BitDepth, ColorType, Decoder, DecodingError, Encoder, EncodingError, Transformations};
use thiserror::Error;

use crate::previews::Picture;
use crate::rendering::Rendered;

/// Each pixel is red, green, blue and how solid it is.
const BYTES_PER_PIXEL: usize = 4;

#[derive(Debug, Error)]
pub enum PictureError {
    #[error(transparent)]
    NotRead(#[from] DecodingError),
    #[error(transparent)]
    NotMade(#[from] EncodingError),
    #[error("the picture is too large")]
    TooLarge,
}

/// As much of a page as fits on a screen.
pub struct ShownPart {
    pub rendered: Rendered,
    /// How far down it starts, in pixels.
    pub top: usize,
}

/// `before` and `now` are PNGs of a whole page, and `height` is that of a screen. The part is the same when the whole page is.
pub fn find_change(
    before: Option<Vec<u8>>,
    now: Option<Vec<u8>>,
    height: usize,
) -> Result<ShownPart, PictureError> {
    let read = |picture: Option<Vec<u8>>| picture.map(Pixels::read).transpose();
    let (before, now) = rayon::join(|| read(before), || read(now));
    let (before, now) = (before?, now?);
    let changed = match (&before, &now) {
        (Some(before), Some(now)) => before.first_other_row(now).unwrap_or_default(),
        _ => 0,
    };
    // With something above it, to recognise the place.
    let top = if changed < height / 2 {
        0
    } else {
        changed - height / 4
    };
    let cut = |pixels: Option<Pixels>| pixels.map(|pixels| pixels.cut(top, height)).transpose();
    let rendered = Rendered {
        before: cut(before)?,
        now: cut(now)?,
    };
    Ok(ShownPart { rendered, top })
}

struct Pixels {
    width: usize,
    /// From the top left, row by row.
    bytes: Vec<u8>,
}

impl Pixels {
    fn read(picture: Vec<u8>) -> Result<Self, PictureError> {
        let mut decoder = Decoder::new(Cursor::new(picture));
        decoder
            .set_transformations(Transformations::normalize_to_color8() | Transformations::ALPHA);
        let mut reader = decoder.read_info()?;
        let size = reader.output_buffer_size().ok_or(PictureError::TooLarge)?;
        let mut bytes = vec![0; size];
        let width = reader.next_frame(&mut bytes)?.width as usize;
        Ok(Self { width, bytes })
    }

    fn rows(&self) -> impl Iterator<Item = &[u8]> {
        self.bytes.chunks_exact(self.width * BYTES_PER_PIXEL)
    }

    /// Null when they are the same. A page that only became longer is another one from where the shorter one ends.
    fn first_other_row(&self, other: &Self) -> Option<usize> {
        let mut both = self.rows().zip(other.rows());
        let shortest = self.rows().count().min(other.rows().count());
        let first = both.position(|(row, other)| row != other);
        first.or_else(|| (self.bytes.len() != other.bytes.len()).then_some(shortest))
    }

    /// See-through below the end of the page, so all parts are as high.
    fn cut(self, top: usize, height: usize) -> Result<Picture, PictureError> {
        let row = self.width * BYTES_PER_PIXEL;
        let mut bytes: Vec<u8> = self
            .rows()
            .skip(top)
            .take(height)
            .flatten()
            .copied()
            .collect();
        bytes.resize(row * height, 0);
        let mut content = Vec::new();
        let mut encoder = Encoder::new(&mut content, self.width as u32, height as u32);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&bytes)?;
        writer.finish()?;
        Ok(Picture {
            format: "png".to_owned(),
            content,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: usize = 8;

    /// Two pixels wide, with a colour for each row.
    fn page(rows: &[u8]) -> Option<Vec<u8>> {
        let pixels = rows
            .iter()
            .flat_map(|colour| [*colour, 0, 0, 255].repeat(2));
        let pixels = Pixels {
            width: 2,
            bytes: pixels.collect(),
        };
        Some(pixels.cut(0, rows.len()).unwrap().content)
    }

    fn colours(picture: Option<Picture>) -> Vec<u8> {
        let pixels = Pixels::read(picture.unwrap().content).unwrap();
        pixels.rows().map(|row| row[0]).collect()
    }

    #[test]
    fn a_change_far_down_is_shown_with_something_above_it() {
        let mut rows = [1; 30];
        let before = page(&rows);
        rows[20] = 2;

        let part = find_change(before, page(&rows), SCREEN).unwrap();

        assert_eq!(part.top, 18);
        assert_eq!(colours(part.rendered.before), [1; 8]);
        assert_eq!(colours(part.rendered.now), [1, 1, 2, 1, 1, 1, 1, 1]);
    }

    #[test]
    fn a_page_that_only_became_longer_is_shown_from_its_old_end() {
        let part = find_change(page(&[1; 20]), page(&[1; 21]), SCREEN).unwrap();

        assert_eq!(part.top, 18);
        assert_eq!(colours(part.rendered.before), [1, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(colours(part.rendered.now), [1, 1, 1, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn the_same_page_and_a_new_page_are_shown_from_the_top() {
        let same = find_change(page(&[1; 30]), page(&[1; 30]), SCREEN).unwrap();
        assert!(same.rendered.looks_the_same());
        assert_eq!(same.top, 0);

        let new = find_change(None, page(&[1; 30]), SCREEN).unwrap();
        assert!(new.rendered.before.is_none());
        assert_eq!((new.top, colours(new.rendered.now)), (0, vec![1; 8]));
    }
}
