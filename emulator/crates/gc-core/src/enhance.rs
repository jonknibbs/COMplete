//! Hook points for optional, per-game enhancements.
//!
//! The core never names a game. A cartridge patch may name an enhancement id
//! ([`crate::patches::Patch::enhancement`]); when that cartridge is inserted,
//! [`crate::System`] asks the installed [`Factory`] to build it and then calls
//! it at fixed points. The game code itself lives outside the core (the
//! `gc-enhance` crate), which installs its factory with [`set_factory`].
//!
//! Accuracy stays the default: with no enhancement patches enabled the list
//! is empty and every hook is skipped.

use std::sync::OnceLock;

use crate::bios::BiosInfo;
use crate::crc32::crc32;
use crate::presentation::FrameOwner;
use crate::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

pub const FRAMEBUFFER_SIZE: usize = SCREEN_WIDTH * SCREEN_HEIGHT;

/// One frame of pen indices (0-4), row-major.
pub type Framebuffer = [u8; FRAMEBUFFER_SIZE];

/// What a [`Enhancement::present`] hook may look at.
pub struct PresentCtx<'a> {
    pub framebuffer: &'a Framebuffer,
    pub bios: BiosInfo,
    /// Which code drew the frame.
    pub owner: FrameOwner,
}

/// An optional behaviour attached to a cartridge through one of its patches.
pub trait Enhancement: Send {
    /// The id a patch names to request this enhancement.
    fn id(&self) -> &'static str;

    /// Recolours a frame that no BIOS colour scene claimed. `rgba` holds the
    /// frame in the LCD palette (RGBA8). Returns `true` when the enhancement
    /// recognised and coloured the frame; later enhancements and colour packs
    /// then leave it alone.
    fn present(&self, _ctx: &PresentCtx, _rgba: &mut [u8]) -> bool {
        false
    }
}

/// Builds the enhancement for an id, or `None` for an unknown id.
pub type Factory = fn(&str) -> Option<Box<dyn Enhancement>>;

static FACTORY: OnceLock<Factory> = OnceLock::new();

/// Installs the process-wide enhancement factory. Only the first call takes
/// effect; frontends call this once at startup, before inserting carts.
pub fn set_factory(factory: Factory) {
    let _ = FACTORY.set(factory);
}

pub(crate) fn create(id: &str) -> Option<Box<dyn Enhancement>> {
    FACTORY.get().and_then(|factory| factory(id))
}

/// A square framebuffer block at (x, y) and the CRC-32 of its pens.
pub type SignatureBlock = (usize, usize, u32);

/// CRC-32 of the `size` x `size` block whose top-left pixel is (x, y).
/// `size` is at most 16.
pub fn block_crc(framebuffer: &Framebuffer, x: usize, y: usize, size: usize) -> u32 {
    let mut buffer = [0; 16 * 16];
    let block = &mut buffer[..size * size];
    for row in 0..size {
        let source = (y + row) * SCREEN_WIDTH + x;
        block[row * size..(row + 1) * size].copy_from_slice(&framebuffer[source..source + size]);
    }
    crc32(block)
}

/// Whether at least `minimum_matches` of the `size`-pixel blocks in
/// `signature` match the frame.
pub fn signature_matches(
    framebuffer: &Framebuffer,
    signature: &[SignatureBlock],
    size: usize,
    minimum_matches: usize,
) -> bool {
    signature
        .iter()
        .filter(|&&(x, y, expected)| block_crc(framebuffer, x, y, size) == expected)
        .count()
        >= minimum_matches
}
