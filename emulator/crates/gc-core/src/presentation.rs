//! What the core itself needs to know about presented frames: which code
//! drew them ([`FrameOwner`], kept in save states), whether the BIOS is one
//! whose screens are recognised, and the plain LCD palette. Colour treatments
//! live in the `gc-enhance` crate behind [`crate::enhance::Enhancement`].

use crate::bios::{BiosInfo, INTERNAL_CRC, KERNEL_CRC};
use crate::enhance::{Framebuffer, SignatureBlock, signature_matches};
use crate::system::PENS;

/// Which code produced a presented frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FrameOwner {
    /// Not tracked, as for bare framebuffers and pre-version-6 save states.
    /// Only the exact menu and logo signatures are coloured.
    #[default]
    Unknown,
    /// The BIOS has not yet handed control to a cartridge.
    Bios,
    /// A cartridge has been launched; the BIOS colour treatment is off.
    Cartridge,
}

/// Whether this is the BIOS pair whose screens are recognised (BIOS colour,
/// game colour, launch tracking and the auto power-off option).
pub fn bios_colour_supported(bios: BiosInfo) -> bool {
    bios.internal_crc == INTERNAL_CRC && bios.kernel_crc == KERNEL_CRC
}

const MENU_SIGNATURE_BLOCK_SIZE: usize = 16;
// Captured from repeated menu frames; the threshold lets a few animated or
// selected icon blocks differ without weakening the match.
const MENU_SIGNATURE_MIN_MATCHES: usize = 15;

const MENU_SIGNATURE: [SignatureBlock; 20] = [
    (0, 0, 0x9957_FEC8),
    (16, 0, 0x870B_B220),
    (32, 0, 0xAEEF_6ADC),
    (160, 0, 0xAC33_BC26),
    (176, 0, 0x3A05_1117),
    (48, 16, 0xA1AF_82CE),
    (64, 16, 0x18CD_AB92),
    (112, 32, 0xE091_9A0B),
    (112, 48, 0x3C17_827E),
    (48, 64, 0xEC76_0FC5),
    (112, 64, 0xF013_B652),
    (80, 80, 0x8EAB_E01E),
    (112, 80, 0xC420_FE54),
    (128, 96, 0xD9BA_2634),
    (0, 112, 0xE455_91F0),
    (64, 112, 0x8237_E078),
    (128, 112, 0xC9DD_710C),
    (0, 128, 0xAD82_E0F9),
    (64, 128, 0x4607_8C48),
    (0, 144, 0x39A9_41E4),
];

/// Whether the BIOS main menu is on screen (its exact signature matches).
/// The menu means the BIOS is back in charge, which launch tracking needs.
pub fn bios_menu_visible(framebuffer: &Framebuffer) -> bool {
    signature_matches(
        framebuffer,
        &MENU_SIGNATURE,
        MENU_SIGNATURE_BLOCK_SIZE,
        MENU_SIGNATURE_MIN_MATCHES,
    )
}

/// RGB colours of the five LCD pens, darkest (0) to lightest (4).
pub type LcdPens = [[u8; 3]; 5];

/// The frame in the plain LCD palette.
pub fn lcd_rgba(framebuffer: &Framebuffer) -> Vec<u8> {
    lcd_rgba_with(framebuffer, &PENS)
}

/// The frame with each pen drawn in `pens` (a display palette).
pub fn lcd_rgba_with(framebuffer: &[u8], pens: &LcdPens) -> Vec<u8> {
    let mut output = Vec::with_capacity(framebuffer.len() * 4);
    for &pen in framebuffer.iter() {
        let [r, g, b] = pens[pen as usize];
        output.extend_from_slice(&[r, g, b, 0xFF]);
    }
    output
}

/// Colours cartridge frames from provenance tags at presentation, such as a
/// colour pack (`gc_host::colour_pack`). Installed with
/// [`crate::System::set_colouriser`]; never part of machine state.
pub trait Colouriser: std::any::Any + Send {
    /// Colours `rgba` (the frame in the LCD palette, RGBA8) for a
    /// cartridge-owned frame that no enhancement claimed. `framebuffer` holds
    /// its pen indices and `tags` the provenance tag of each pixel.
    fn colour(
        &self,
        rgba: &mut [u8],
        framebuffer: &[u8],
        tags: &[u32],
        carts: &[Option<crate::Cart>; 2],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enhance::FRAMEBUFFER_SIZE;

    #[test]
    fn lcd_palette_maps_each_pen() {
        let mut framebuffer = Box::new([0; FRAMEBUFFER_SIZE]);
        framebuffer[1] = 4;
        let rgba = lcd_rgba(&framebuffer);
        assert_eq!(rgba.len(), FRAMEBUFFER_SIZE * 4);
        assert_eq!(rgba[..4], [PENS[0][0], PENS[0][1], PENS[0][2], 0xFF]);
        assert_eq!(rgba[4..8], [PENS[4][0], PENS[4][1], PENS[4][2], 0xFF]);
    }

    #[test]
    fn unknown_bios_is_not_recognised() {
        let unknown = BiosInfo {
            internal_crc: INTERNAL_CRC ^ 1,
            kernel_crc: KERNEL_CRC,
        };
        assert!(!bios_colour_supported(unknown));
        assert!(!bios_menu_visible(&[4; FRAMEBUFFER_SIZE]));
    }
}
