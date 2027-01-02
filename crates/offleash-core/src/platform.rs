//! Everything that is different on Windows and Linux. The rest of the code never asks which one it runs on.

#[cfg(windows)]
#[path = "platform/windows.rs"]
mod system;

#[cfg(not(windows))]
#[path = "platform/linux.rs"]
mod system;

pub use system::{
    CAN_USE_WINDOWS, app_id, check_reader, check_screen, run_own_command, start_alone,
};
pub(crate) use system::{
    Family, ProgramWindows, START_MENU_ENTRY, START_MENU_FOLDER, add_arguments, command_after,
    file_names, hide_console, is_program, make_folders_of_user, open_at_end, out_of_sight,
    release_file, start_with_pipes, system_folder, through_itself, with_slashes, without_path_mark,
    write_start_menu_entry,
};

/// How the windows of a program look, with the pixels from the top left.
#[derive(PartialEq, Eq)]
pub(crate) struct Look {
    pub width: usize,
    pub height: usize,
    /// Blue, green, red and one that means nothing, for each of them.
    pub pixels: Vec<u8>,
}

#[cfg_attr(
    not(any(windows, test)),
    expect(dead_code, reason = "only Windows can do this yet")
)]
impl Look {
    /// For each pixel.
    pub const BYTES: usize = 4;

    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width * height * Self::BYTES],
        }
    }

    /// Draws a part of another picture, and leaves out what is next to this one. Each place is from the left and the top.
    pub fn put(
        &mut self,
        picture: &[u8],
        picture_width: usize,
        from: (usize, usize),
        size: (usize, usize),
        to: (i32, i32),
    ) {
        // A window can become smaller between measuring and drawing it.
        let picture_height = picture.len() / (picture_width * Self::BYTES);
        let size = (
            size.0.min(picture_width.saturating_sub(from.0)),
            size.1.min(picture_height.saturating_sub(from.1)),
        );
        // What sticks out on the left or above.
        let left_out = |to: i32| usize::try_from(-to).unwrap_or(0);
        let at = |to: i32| usize::try_from(to).unwrap_or(0);
        let (x, y) = (at(to.0), at(to.1));
        let columns = size.0.saturating_sub(left_out(to.0));
        let columns = columns.min(self.width.saturating_sub(x));
        let rows = size.1.saturating_sub(left_out(to.1));
        let rows = rows.min(self.height.saturating_sub(y));
        if columns == 0 {
            return;
        }
        let (from_x, from_y) = (from.0 + left_out(to.0), from.1 + left_out(to.1));
        let bytes = columns * Self::BYTES;
        for row in 0..rows {
            let read = ((from_y + row) * picture_width + from_x) * Self::BYTES;
            let write = ((y + row) * self.width + x) * Self::BYTES;
            self.pixels[write..write + bytes].copy_from_slice(&picture[read..read + bytes]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_can_stick_out_of_the_picture() {
        let window: Vec<u8> = (1..=9).flat_map(|pixel| [pixel; Look::BYTES]).collect();
        let drawn = |to| {
            let mut look = Look::new(3, 2);
            look.put(&window, 3, (0, 0), (3, 3), to);
            let pixels = look.pixels.chunks(Look::BYTES).map(|pixel| pixel[0]);
            pixels.collect::<Vec<u8>>()
        };

        assert_eq!(drawn((0, 0)), [1, 2, 3, 4, 5, 6]);
        assert_eq!(drawn((-1, -2)), [8, 9, 0, 0, 0, 0]);
        assert_eq!(drawn((2, 1)), [0, 0, 0, 0, 0, 1]);
        assert_eq!(drawn((5, 0)), [0; 6]);
    }

    #[test]
    fn a_picture_can_be_smaller_than_what_was_measured() {
        let window = [1; 2 * Look::BYTES];
        let mut look = Look::new(3, 2);
        look.put(&window, 2, (1, 0), (3, 2), (0, 0));
        let pixels = look.pixels.chunks(Look::BYTES).map(|pixel| pixel[0]);
        assert_eq!(pixels.collect::<Vec<u8>>(), [1, 0, 0, 0, 0, 0]);
    }
}
