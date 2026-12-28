//! A place on a picture of something that runs.

use serde::{Deserialize, Serialize};

/// In pixels of what runs, from its top left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
}
