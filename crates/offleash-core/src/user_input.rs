//! What the user does with the mouse and the keys, for a program that runs elsewhere.

use serde::{Deserialize, Serialize};

use crate::spot::Spot;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// What the user does with a program. Places are in pixels of its picture. Keys are named as in GPUI, such as `right` and
/// `a`, with `shift`, `ctrl` and `alt` as keys of their own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Input {
    Move {
        to: Spot,
    },
    Button {
        at: Spot,
        button: MouseButton,
        is_down: bool,
        /// Right after each other, from one.
        clicks: usize,
    },
    /// How far, to the right and down.
    Scroll {
        at: Spot,
        right: f32,
        down: f32,
    },
    Key {
        name: String,
        /// What it types. Empty for a key such as `right`.
        text: String,
        is_down: bool,
    },
    /// In pixels. Only a program without a script hears about this one.
    Resize {
        width: u32,
        height: u32,
    },
}
