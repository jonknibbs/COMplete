//! Hook points for optional, per-game enhancements.
//!
//! The core never names a game. A cartridge patch may name an enhancement id
//! ([`crate::patches::Patch::enhancement`]); when that cartridge is inserted,
//! [`crate::System`] asks the installed [`Registry`] to build it and then
//! calls it at fixed points. The registry may also name enhancements that are
//! always built (such as BIOS colour, which a host option switches on). The
//! game code itself lives outside the core (the `gc-enhance` crate), which
//! installs its registry with [`set_registry`].
//!
//! Accuracy stays the default: enhancements are display-only or opt-in, and
//! without a registry the list is empty.

use std::sync::OnceLock;

use crate::bios::BiosInfo;
use crate::crc32::crc32;
use crate::presentation::FrameOwner;
use crate::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

pub const FRAMEBUFFER_SIZE: usize = SCREEN_WIDTH * SCREEN_HEIGHT;

/// One frame of pen indices (0-4), row-major.
pub type Framebuffer = [u8; FRAMEBUFFER_SIZE];

/// What the presentation hooks may look at.
pub struct PresentCtx<'a> {
    pub framebuffer: &'a Framebuffer,
    pub bios: BiosInfo,
    /// Which code drew the frame.
    pub owner: FrameOwner,
    /// The host's BIOS colour option.
    pub bios_color: bool,
    /// The last frame the BIOS drew.
    pub last_bios_frame: &'a Framebuffer,
    /// Cartridge-owned frames since the cartridge was launched.
    pub frames_since_launch: u32,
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

    /// Runs for every enhancement after the `present` pass, whoever claimed
    /// the frame, and before any colour pack.
    fn finish(&self, _ctx: &PresentCtx, _rgba: &mut [u8]) {}
}

/// The enhancements a frontend makes available.
pub struct Registry {
    /// Builds the enhancement for an id, or `None` for an unknown id.
    pub create: fn(&str) -> Option<Box<dyn Enhancement>>,
    /// Ids built for every system, ahead of any a patch requests.
    pub always_on: &'static [&'static str],
}

static REGISTRY: OnceLock<Registry> = OnceLock::new();

/// Installs the process-wide enhancement registry. Only the first call takes
/// effect; frontends call this once at startup, before creating a `System`.
pub fn set_registry(registry: Registry) {
    let _ = REGISTRY.set(registry);
}

pub(crate) fn create(id: &str) -> Option<Box<dyn Enhancement>> {
    REGISTRY.get().and_then(|registry| (registry.create)(id))
}

pub(crate) fn always_on() -> &'static [&'static str] {
    REGISTRY.get().map_or(&[], |registry| registry.always_on)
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
