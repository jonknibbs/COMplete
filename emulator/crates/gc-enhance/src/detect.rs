//! Frame-recognition helpers shared by the colour enhancements.

pub use gc_core::enhance::{FRAMEBUFFER_SIZE, SignatureBlock, block_crc, signature_matches};

/// Five RGB colours, one per LCD pen.
pub type Palette = [[u8; 3]; 5];

/// Inclusive screen rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: usize,
    pub top: usize,
    pub right: usize,
    pub bottom: usize,
}

impl Rect {
    pub fn contains(self, x: usize, y: usize) -> bool {
        (self.left..=self.right).contains(&x) && (self.top..=self.bottom).contains(&y)
    }

    pub fn intersects(self, other: Rect) -> bool {
        self.left <= other.right
            && other.left <= self.right
            && self.top <= other.bottom
            && other.top <= self.bottom
    }
}
