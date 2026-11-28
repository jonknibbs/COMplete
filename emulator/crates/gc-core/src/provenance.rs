//! Host-only colour provenance: one tag per physical VRAM and extended-RAM
//! pixel naming the artwork or routine that produced it. See
//! `docs/colour-pack-plan.md`.
//!
//! Tags are never read by emulated code and are not part of save states, so
//! tracking cannot change machine behaviour. A tag stores no colour; a
//! [`crate::colour_pack::ColourPack`] maps tags to colours at presentation.

use crate::memory::{EXT_RAM_SIZE, VRAM_SIZE};
use crate::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// No known origin: never written while tracking, or written by code that
/// could not be resolved to a ROM address.
pub const TAG_UNKNOWN: u32 = 0;

const KIND_SHIFT: u32 = 29;
const SLOT_BIT: u32 = 1 << 28;
const PAYLOAD_MASK: u32 = SLOT_BIT - 1;

const KIND_CART_PIXEL: u32 = 1;
const KIND_KERNEL_PIXEL: u32 = 2;
const KIND_CART_WRITER: u32 = 3;
const KIND_KERNEL_WRITER: u32 = 4;
const KIND_INTERNAL_WRITER: u32 = 5;

/// Read-only memory a tag refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TagSource {
    /// Cartridge slot (0 or 1); offsets index [`crate::Cart::rom`].
    Cart(usize),
    /// External BIOS (kernel) ROM.
    Kernel,
    /// Internal BIOS ROM (writers only).
    Internal,
}

/// A decoded tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tag {
    Unknown,
    /// Copied from a source pixel: byte `offset`, MSB-first `pixel` 0-3.
    Pixel {
        source: TagSource,
        offset: usize,
        pixel: u8,
    },
    /// Written by the CPU instruction at `offset` in `source`.
    Writer {
        source: TagSource,
        offset: usize,
    },
}

impl Tag {
    pub fn decode(tag: u32) -> Tag {
        let slot = usize::from(tag & SLOT_BIT != 0);
        let payload = (tag & PAYLOAD_MASK) as usize;
        let pixel = |source| Tag::Pixel {
            source,
            offset: payload >> 2,
            pixel: (payload & 3) as u8,
        };
        let writer = |source| Tag::Writer {
            source,
            offset: payload,
        };
        match tag >> KIND_SHIFT {
            KIND_CART_PIXEL => pixel(TagSource::Cart(slot)),
            KIND_KERNEL_PIXEL => pixel(TagSource::Kernel),
            KIND_CART_WRITER => writer(TagSource::Cart(slot)),
            KIND_KERNEL_WRITER => writer(TagSource::Kernel),
            KIND_INTERNAL_WRITER => writer(TagSource::Internal),
            _ => Tag::Unknown,
        }
    }
}

fn encode(kind: u32, slot: usize, payload: usize) -> u32 {
    (kind << KIND_SHIFT) | if slot != 0 { SLOT_BIT } else { 0 } | (payload as u32 & PAYLOAD_MASK)
}

/// Tag of source pixel `pixel` (0-3, MSB first) of ROM byte `offset`.
pub(crate) fn pixel_tag(source: TagSource, offset: usize, pixel: usize) -> u32 {
    let payload = (offset << 2) | (pixel & 3);
    match source {
        TagSource::Cart(slot) => encode(KIND_CART_PIXEL, slot, payload),
        TagSource::Kernel => encode(KIND_KERNEL_PIXEL, 0, payload),
        TagSource::Internal => TAG_UNKNOWN,
    }
}

/// Tag of pixels written by the instruction at ROM byte `offset`.
pub(crate) fn writer_tag(source: TagSource, offset: usize) -> u32 {
    match source {
        TagSource::Cart(slot) => encode(KIND_CART_WRITER, slot, offset),
        TagSource::Kernel => encode(KIND_KERNEL_WRITER, 0, offset),
        TagSource::Internal => encode(KIND_INTERNAL_WRITER, 0, offset),
    }
}

/// Most blits kept between [`crate::System::take_source_blits`] calls.
pub const MAX_LOGGED_BLITS: usize = 1 << 16;

/// One DMA transfer that read cartridge or kernel ROM, for sprite-frame
/// tools: which artwork rectangle was drawn, where, and by which routine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceBlit {
    pub source: TagSource,
    /// Index (in [`crate::Cart::rom`] or the kernel) of the 16 KiB bank read.
    pub bank_base: usize,
    /// First source pixel column (0-255) and row (0-255) in the bank.
    pub x: u8,
    pub y: u8,
    pub width: u16,
    pub height: u16,
    /// Columns or rows were read right to left or bottom to top.
    pub reverse_x: bool,
    pub reverse_y: bool,
    /// Destination is extended RAM rather than VRAM.
    pub to_ext: bool,
    /// Destination pixel column and row (in VRAM, screen y and x).
    pub dest_x: u8,
    pub dest_y: u8,
    /// Writer tag of the instruction that started the transfer.
    pub routine: u32,
}

/// Tag planes for VRAM, extended RAM and the presented screen.
pub struct Provenance {
    /// `byte * 4 + pixel` for both VRAM pages.
    pub(crate) vram: Box<[u32]>,
    pub(crate) ext: Box<[u32]>,
    /// Row-major screen tags captured with [`crate::System::framebuffer`].
    pub(crate) screen: Box<[u32]>,
    /// Tag for CPU writes made by the instruction now executing.
    pub(crate) writer: u32,
    /// Writer tag of the instruction that last armed DMC.
    pub(crate) dma_routine: u32,
    /// ROM blits since the last take, while logging is on.
    pub(crate) blits: Option<Vec<SourceBlit>>,
}

impl Default for Provenance {
    fn default() -> Self {
        Self {
            vram: vec![TAG_UNKNOWN; VRAM_SIZE * 4].into_boxed_slice(),
            ext: vec![TAG_UNKNOWN; EXT_RAM_SIZE * 4].into_boxed_slice(),
            screen: vec![TAG_UNKNOWN; SCREEN_WIDTH * SCREEN_HEIGHT].into_boxed_slice(),
            writer: TAG_UNKNOWN,
            dma_routine: TAG_UNKNOWN,
            blits: None,
        }
    }
}

impl Provenance {
    pub(crate) fn clear(&mut self) {
        self.vram.fill(TAG_UNKNOWN);
        self.ext.fill(TAG_UNKNOWN);
        self.screen.fill(TAG_UNKNOWN);
        self.writer = TAG_UNKNOWN;
        self.dma_routine = TAG_UNKNOWN;
        if let Some(blits) = &mut self.blits {
            blits.clear();
        }
    }

    #[inline]
    pub(crate) fn log_blit(&mut self, blit: SourceBlit) {
        if let Some(blits) = &mut self.blits
            && blits.len() < MAX_LOGGED_BLITS
        {
            blits.push(blit);
        }
    }

    /// Tags of the presented frame, row-major 200x160.
    pub fn screen(&self) -> &[u32] {
        &self.screen
    }

    /// Tag of one physical VRAM pixel.
    pub fn vram_tag(&self, byte: usize, pixel: usize) -> u32 {
        self.vram
            .get(byte * 4 + pixel)
            .copied()
            .unwrap_or(TAG_UNKNOWN)
    }

    #[inline]
    pub(crate) fn mark_cpu_vram(&mut self, byte: usize) {
        if let Some(pixels) = self.vram.get_mut(byte * 4..byte * 4 + 4) {
            pixels.fill(self.writer);
        }
    }

    #[inline]
    pub(crate) fn mark_cpu_ext(&mut self, byte: usize) {
        if let Some(pixels) = self.ext.get_mut(byte * 4..byte * 4 + 4) {
            pixels.fill(self.writer);
        }
    }

    /// Copies the tags of the VRAM page at `base` in LCD scan order.
    pub(crate) fn capture_screen(&mut self, base: Option<usize>) {
        let Some(base) = base else {
            self.screen.fill(TAG_UNKNOWN);
            return;
        };
        for x in 0..SCREEN_WIDTH {
            for y in 0..SCREEN_HEIGHT {
                let byte = base + 40 * x + y / 4;
                self.screen[y * SCREEN_WIDTH + x] = self.vram[byte * 4 + y % 4];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_round_trip_every_kind_and_slot() {
        for slot in 0..2 {
            let tag = pixel_tag(TagSource::Cart(slot), 0x1F_FFFF, 3);
            assert_eq!(
                Tag::decode(tag),
                Tag::Pixel {
                    source: TagSource::Cart(slot),
                    offset: 0x1F_FFFF,
                    pixel: 3
                }
            );
            assert_eq!(
                Tag::decode(writer_tag(TagSource::Cart(slot), 0x12345)),
                Tag::Writer {
                    source: TagSource::Cart(slot),
                    offset: 0x12345
                }
            );
        }
        assert_eq!(
            Tag::decode(pixel_tag(TagSource::Kernel, 0x3FFFF, 1)),
            Tag::Pixel {
                source: TagSource::Kernel,
                offset: 0x3FFFF,
                pixel: 1
            }
        );
        assert_eq!(
            Tag::decode(writer_tag(TagSource::Internal, 0x123)),
            Tag::Writer {
                source: TagSource::Internal,
                offset: 0x123
            }
        );
        assert_eq!(Tag::decode(TAG_UNKNOWN), Tag::Unknown);
        assert_ne!(pixel_tag(TagSource::Kernel, 0, 0), TAG_UNKNOWN);
    }

    fn cpu_write_system() -> crate::System {
        use crate::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
        let code = [
            0x7A, 0x00, 0x01, // 1020: movw rr2,#$0001
            0x39, 0x8A, 0xA0, 0x00, // 1023: mov $A000(rr2),r1
            0xF1, // halt
        ];
        let mut internal = [0; INTERNAL_SIZE];
        internal[0x20..0x20 + code.len()].copy_from_slice(&code);
        crate::System::new(Bios::from_bytes(&internal, &[0; KERNEL_SIZE]).unwrap())
    }

    #[test]
    fn tracking_tags_cpu_writes_by_writer_without_changing_machine_state() {
        let mut plain = cpu_write_system();
        let mut tracked = cpu_write_system();
        tracked.set_colour_tracking(true);
        for _ in 0..6 {
            plain.step();
            tracked.step();
            assert_eq!(tracked.save_state(), plain.save_state());
        }
        let prov = tracked.machine.bus.provenance().unwrap();
        for k in 0..4 {
            assert_eq!(prov.vram_tag(1, k), writer_tag(TagSource::Internal, 0x23));
        }
        assert_eq!(prov.vram_tag(0, 0), TAG_UNKNOWN);
        assert_eq!(tracked.run_frame(), plain.run_frame());
        assert_eq!(tracked.save_state(), plain.save_state());
    }

    #[test]
    fn dma_tags_follow_artwork_through_ram_and_pages_into_the_pack() {
        use crate::cart::Cart;
        use crate::colour_pack::{ColourPack, PackSource, Ramp};
        use crate::cpu::Bus;
        use crate::presentation::FrameOwner;
        use crate::regs;

        let mut system = cpu_write_system();
        system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
        system.machine.bus.carts[0].as_mut().unwrap().rom[0x40000] = 0x1B;
        system.set_colour_tracking(true);
        let blit = |system: &mut crate::System, setup: &[(u16, u8)]| {
            for &(reg, value) in setup {
                system.machine.bus.write(reg, value);
            }
            system.machine.bus.handle_dma();
        };
        // Cartridge ROM bank 16 (offset 0x40000) to VRAM page 0, opaque.
        blit(
            &mut system,
            &[
                (regs::P3, 0x40),
                (regs::DMBR, 0x10),
                (regs::DMX1, 0),
                (regs::DMY1, 0),
                (regs::DMX2, 0),
                (regs::DMY2, 0),
                (regs::DMDX, 3),
                (regs::DMDY, 0),
                (regs::DMPL, 0xE4),
                (regs::DMVP, 0),
                (regs::DMC, 0x83),
            ],
        );
        let source = |k| pixel_tag(TagSource::Cart(0), 0x40000, k);
        let prov = system.machine.bus.provenance().unwrap();
        for k in 0..4 {
            assert_eq!(prov.vram_tag(0, k), source(k));
        }
        // A transparent blit of zero pixels keeps the destination tags.
        blit(&mut system, &[(regs::DMX1, 4), (regs::DMC, 0x82)]);
        let prov = system.machine.bus.provenance().unwrap();
        assert!((0..4).all(|k| prov.vram_tag(0, k) == source(k)));
        // VRAM page 0 to extended RAM, then extended RAM to VRAM page 1.
        blit(&mut system, &[(regs::DMX1, 0), (regs::DMC, 0x87)]);
        blit(&mut system, &[(regs::DMVP, 2), (regs::DMC, 0x85)]);
        let prov = system.machine.bus.provenance().unwrap();
        assert!((0..4).all(|k| prov.ext[k] == source(k)));
        assert!((0..4).all(|k| prov.vram_tag(0x2000, k) == source(k)));

        system.machine.bus.write(regs::LCDC, 0xC0);
        system.render();
        system.machine.frame_owner = FrameOwner::Cartridge;
        let tags = system.screen_tags().unwrap();
        assert!((0..4).all(|y| tags[y * SCREEN_WIDTH] == source(y)));

        let mut pack = ColourPack::for_cart(system.machine.bus.carts[0].as_ref().unwrap());
        let ramp = Ramp::from_base("red", [200, 30, 30]);
        pack.set_ramp(1, ramp.clone()).unwrap();
        // Cartridge offset 0x40000 mirrors file offset 0 of a 32 KiB image.
        pack.set_pixel(PackSource::Cart, 0, 2, Some(1));
        system.set_colour_pack(Some(pack));
        let rgba = system.framebuffer_rgba();
        let at = |y: usize| &rgba[y * SCREEN_WIDTH * 4..y * SCREEN_WIDTH * 4 + 3];
        let pen = system.machine.framebuffer[2 * SCREEN_WIDTH] as usize;
        assert_eq!(at(2), ramp.colors[pen]);
        let pen = system.machine.framebuffer[SCREEN_WIDTH] as usize;
        assert_eq!(at(1), crate::system::PENS[pen]);
        let coverage = system.colour_coverage().unwrap();
        assert_eq!(coverage.coloured, 1);
        assert_eq!(coverage.uncoloured, 3);

        // BIOS-owned frames are never pack-coloured.
        system.machine.frame_owner = FrameOwner::Bios;
        let pen = system.machine.framebuffer[2 * SCREEN_WIDTH] as usize;
        assert_eq!(
            &system.framebuffer_rgba()[2 * SCREEN_WIDTH * 4..][..3],
            crate::system::PENS[pen]
        );

        // Tags are cleared when the artwork they name can change.
        let state = system.save_state();
        system.load_state(&state).unwrap();
        assert!(
            system
                .screen_tags()
                .unwrap()
                .iter()
                .all(|&t| t == TAG_UNKNOWN)
        );
    }

    #[test]
    fn screen_capture_follows_lcd_column_order() {
        let mut p = Provenance::default();
        // Screen column 3, rows 4..8 are VRAM byte 3 * 40 + 1 of page 1.
        let byte = 0x2000 + 3 * 40 + 1;
        for k in 0..4 {
            p.vram[byte * 4 + k] = 100 + k as u32;
        }
        p.capture_screen(Some(0x2000));
        for k in 0..4 {
            assert_eq!(p.screen[(4 + k) * SCREEN_WIDTH + 3], 100 + k as u32);
        }
        p.capture_screen(None);
        assert!(p.screen.iter().all(|&t| t == TAG_UNKNOWN));
    }
}
