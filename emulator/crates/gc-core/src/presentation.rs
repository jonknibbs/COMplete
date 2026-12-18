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

/// The host-side presentation state a [`System`](crate::System) keeps beside
/// the machine: the last BIOS frame and the count of cartridge frames since
/// launch (for the launch carry-over), the LCD pens and any colouriser. It
/// turns the machine's framebuffer into the RGBA frame frontends show. None
/// of it is in save states.
pub(crate) struct Presenter {
    /// Cartridge-owned frames presented since the launch (saturating).
    frames_since_launch: u32,
    /// The last BIOS-owned frame, for the launch carry-over.
    last_bios_frame: Box<Framebuffer>,
    /// Host-only colouriser (a colour pack) applied to cartridge frames.
    colouriser: Option<Box<dyn Colouriser>>,
    /// Colours of the five LCD pens in presented frames ([`PENS`] unless
    /// changed with [`Self::set_lcd_pens`]).
    lcd_pens: LcdPens,
}

/// What [`Presenter::rgba`] reads from the machine.
pub(crate) struct Frame<'a> {
    pub framebuffer: &'a Framebuffer,
    pub owner: FrameOwner,
    /// The BIOS; its CRCs are only computed when an enhancement presents.
    pub bios: &'a crate::bios::Bios,
    /// Provenance tag of each pixel, while colour tracking is on.
    pub tags: Option<&'a [u32]>,
    pub carts: &'a [Option<crate::Cart>; 2],
}

impl Presenter {
    pub(crate) fn new() -> Self {
        Presenter {
            frames_since_launch: 0,
            last_bios_frame: Box::new([4; crate::enhance::FRAMEBUFFER_SIZE]),
            colouriser: None,
            lcd_pens: PENS,
        }
    }

    /// The BIOS has just launched a cartridge.
    pub(crate) fn launched(&mut self) {
        self.frames_since_launch = 0;
    }

    /// A state was loaded: the launch happened long enough ago that no
    /// carry-over applies.
    pub(crate) fn loaded_state(&mut self) {
        self.frames_since_launch = u32::MAX;
    }

    /// Records a completed frame and who drew it.
    pub(crate) fn frame_done(&mut self, framebuffer: &Framebuffer, owner: FrameOwner) {
        match owner {
            FrameOwner::Bios => self.last_bios_frame.copy_from_slice(framebuffer),
            FrameOwner::Cartridge => {
                self.frames_since_launch = self.frames_since_launch.saturating_add(1);
            }
            FrameOwner::Unknown => {}
        }
    }

    pub(crate) fn set_colouriser(&mut self, colouriser: Option<Box<dyn Colouriser>>) {
        self.colouriser = colouriser;
    }

    pub(crate) fn colouriser(&self) -> Option<&dyn Colouriser> {
        self.colouriser.as_deref()
    }

    pub(crate) fn set_lcd_pens(&mut self, pens: LcdPens) {
        self.lcd_pens = pens;
    }

    pub(crate) fn lcd_pens(&self) -> &LcdPens {
        &self.lcd_pens
    }

    /// The frame as RGBA8. Enhancements recolour it (BIOS colour only when
    /// `bios_colour` is set), then any colouriser colours cartridge frames
    /// that no enhancement claimed, then enhancements draw their overlays.
    pub(crate) fn rgba(
        &self,
        frame: &Frame,
        enhancements: &crate::enhance::set::Enhancements,
        bios_colour: bool,
    ) -> Vec<u8> {
        let mut rgba = lcd_rgba_with(&frame.framebuffer[..], &self.lcd_pens);
        if enhancements.active().is_empty() {
            self.colour(frame, &mut rgba);
            return rgba;
        }
        let ctx = crate::enhance::PresentCtx {
            framebuffer: frame.framebuffer,
            bios: frame.bios.info(),
            owner: frame.owner,
            bios_colour,
            last_bios_frame: &self.last_bios_frame,
            frames_since_launch: self.frames_since_launch,
        };
        if !enhancements.present(&ctx, &mut rgba) {
            self.colour(frame, &mut rgba);
        }
        enhancements.overlay(&ctx, &mut rgba);
        rgba
    }

    /// Colours a cartridge frame with the colour pack, if any. BIOS frames
    /// keep their own treatment.
    fn colour(&self, frame: &Frame, rgba: &mut [u8]) {
        if let (Some(colouriser), Some(tags)) = (&self.colouriser, frame.tags)
            && frame.owner != FrameOwner::Bios
        {
            colouriser.colour(rgba, &frame.framebuffer[..], tags, frame.carts);
        }
    }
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
    fn overlays_are_drawn_over_the_colour_pack() {
        use crate::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
        use crate::enhance::{Enhancement, PresentCtx, Registry, set::Enhancements};

        struct Paint;
        impl Colouriser for Paint {
            fn colour(&self, rgba: &mut [u8], _: &[u8], _: &[u32], _: &[Option<crate::Cart>; 2]) {
                rgba.fill(7);
            }
        }
        struct Dot;
        impl Enhancement for Dot {
            fn id(&self) -> &'static str {
                "test/dot"
            }
            fn overlay(&self, _: &PresentCtx, rgba: &mut [u8]) {
                rgba[0] = 200;
            }
        }
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &vec![0; KERNEL_SIZE]).unwrap();
        let mut bus = crate::bus::GameComBus::new(bios.clone());
        let mut enhancements = Enhancements::new(Registry {
            create: |_| Some(Box::new(Dot)),
            always_on: &["test/dot"],
            ids: &["test/dot"],
        });
        enhancements.refresh(std::iter::empty(), &mut bus);
        let mut presenter = Presenter::new();
        presenter.set_colouriser(Some(Box::new(Paint)));
        let framebuffer = Box::new([0; FRAMEBUFFER_SIZE]);
        let tags = vec![0; FRAMEBUFFER_SIZE];
        let frame = Frame {
            framebuffer: &framebuffer,
            owner: FrameOwner::Cartridge,
            bios: &bios,
            tags: Some(&tags),
            carts: &[None, None],
        };
        let rgba = presenter.rgba(&frame, &enhancements, false);
        assert_eq!(rgba[..2], [200, 7], "the overlay's pixel, then the pack's");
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
