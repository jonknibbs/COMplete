//! Optional, non-emulated graphics diagnostics collected at instruction boundaries.

use crate::bus::VRAM_SIZE;
use crate::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

pub const VRAM_PAGE_SIZE: usize = 0x2000;
pub const CPU_WRITE: u8 = 1;
pub const DMA_WRITE: u8 = 2;
pub const TRANSPARENT_PIXEL: u8 = 0xFF;

// Keep previews bounded even if a program issues many maximum-size blits.
const MAX_PREVIEW_PIXELS_PER_FRAME: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmaRegion {
    Vram,
    ExtendedRam,
    KernelRom,
    CartridgeRom(usize),
}

/// A DMA address is `base + start`; subsequent addresses wrap within `mask`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaSurface {
    pub region: DmaRegion,
    pub base: usize,
    pub start: usize,
    pub mask: usize,
    pub stride: usize,
}

impl DmaSurface {
    pub fn address(self) -> usize {
        self.base + self.start
    }
}

/// Inclusive screen-coordinate bounds of pixels actually written by a blit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelBounds {
    pub min_x: usize,
    pub min_y: usize,
    pub max_x: usize,
    pub max_y: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmaBlit {
    pub source: DmaSurface,
    pub destination: DmaSurface,
    pub source_x: u8,
    pub source_y: u8,
    pub destination_x: u8,
    pub destination_y: u8,
    pub width: u16,
    pub height: u16,
    pub reverse_source_x: bool,
    pub reverse_source_y: bool,
    pub palette: u8,
    pub transparent_zero: bool,
    /// PC of the instruction that armed DMC, if observed while tracing.
    pub start_pc: Option<u16>,
    /// Palette-mapped pixels in DMA row-major order, or transparent pixels.
    /// `None` means the frame's preview memory limit was reached.
    pub pixels: Option<Vec<u8>>,
    pub destination_bounds: [Option<PixelBounds>; 2],
}

#[derive(Clone)]
pub struct GraphicsFrame {
    pub number: u64,
    /// Capture began after the start of this frame.
    pub partial: bool,
    pub blits: Vec<DmaBlit>,
    pub omitted_previews: usize,
    writes: Vec<u8>,
    preview_pixels: usize,
}

impl GraphicsFrame {
    fn new(number: u64, partial: bool) -> Self {
        Self {
            number,
            partial,
            blits: Vec::new(),
            omitted_previews: 0,
            writes: vec![0; VRAM_SIZE * 4],
            preview_pixels: 0,
        }
    }

    fn reset(&mut self, number: u64, partial: bool) {
        self.number = number;
        self.partial = partial;
        self.blits.clear();
        self.omitted_previews = 0;
        self.writes.fill(0);
        self.preview_pixels = 0;
    }

    /// Write flags for one MSB-first pixel within a physical VRAM byte.
    pub fn vram_write_flags(&self, byte_offset: usize, pixel_in_byte: usize) -> Option<u8> {
        if byte_offset >= VRAM_SIZE || pixel_in_byte >= 4 {
            return None;
        }
        Some(self.writes[byte_offset * 4 + pixel_in_byte])
    }

    pub(crate) fn preview(&mut self, width: u16, height: u16) -> Option<Vec<u8>> {
        let count = usize::from(width) * usize::from(height);
        if count > MAX_PREVIEW_PIXELS_PER_FRAME - self.preview_pixels {
            self.omitted_previews += 1;
            return None;
        }
        self.preview_pixels += count;
        Some(vec![TRANSPARENT_PIXEL; count])
    }

    pub(crate) fn mark_cpu_write(&mut self, byte_offset: usize) {
        if let Some(pixels) = self.writes.get_mut(byte_offset * 4..byte_offset * 4 + 4) {
            for pixel in pixels {
                *pixel |= CPU_WRITE;
            }
        }
    }

    pub(crate) fn mark_dma_write(
        &mut self,
        byte_offset: usize,
        pixel_in_byte: usize,
        bounds: &mut [Option<PixelBounds>; 2],
    ) {
        if byte_offset >= VRAM_SIZE || pixel_in_byte >= 4 {
            return;
        }
        self.writes[byte_offset * 4 + pixel_in_byte] |= DMA_WRITE;
        let page = byte_offset / VRAM_PAGE_SIZE;
        let in_page = byte_offset % VRAM_PAGE_SIZE;
        if in_page >= SCREEN_WIDTH * SCREEN_HEIGHT / 4 {
            return;
        }
        let x = in_page / (SCREEN_HEIGHT / 4);
        let y = (in_page % (SCREEN_HEIGHT / 4)) * 4 + pixel_in_byte;
        match &mut bounds[page] {
            Some(rect) => {
                rect.min_x = rect.min_x.min(x);
                rect.min_y = rect.min_y.min(y);
                rect.max_x = rect.max_x.max(x);
                rect.max_y = rect.max_y.max(y);
            }
            slot @ None => {
                *slot = Some(PixelBounds {
                    min_x: x,
                    min_y: y,
                    max_x: x,
                    max_y: y,
                });
            }
        }
    }
}

/// The in-progress and most recently completed frame; not part of save states.
pub struct GraphicsTrace {
    current: GraphicsFrame,
    completed: Option<GraphicsFrame>,
    revision: u64,
    pub(crate) in_cpu_step: bool,
    pub(crate) dmc_written: bool,
    pub(crate) start_pc: Option<u16>,
}

impl GraphicsTrace {
    pub(crate) fn new(number: u64, partial: bool) -> Self {
        Self {
            current: GraphicsFrame::new(number, partial),
            completed: None,
            revision: 0,
            in_cpu_step: false,
            dmc_written: false,
            start_pc: None,
        }
    }

    pub fn current(&self) -> &GraphicsFrame {
        &self.current
    }

    pub fn completed(&self) -> Option<&GraphicsFrame> {
        self.completed.as_ref()
    }

    /// Changes when a reset or successful state load invalidates the capture.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn current_mut(&mut self) -> &mut GraphicsFrame {
        &mut self.current
    }

    pub(crate) fn reset(&mut self, number: u64, partial: bool) {
        self.revision = self.revision.wrapping_add(1);
        self.current.reset(number, partial);
        self.completed = None;
        self.in_cpu_step = false;
        self.dmc_written = false;
        self.start_pc = None;
    }

    pub(crate) fn finish_frame(&mut self, number: u64) {
        let mut next = self
            .completed
            .take()
            .unwrap_or_else(|| GraphicsFrame::new(number + 1, false));
        next.reset(number + 1, false);
        std::mem::swap(&mut self.current, &mut next);
        self.completed = Some(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
    use crate::cart::Cart;
    use crate::cpu::Bus;
    use crate::{System, regs};

    fn program_system() -> (System, u16) {
        let code = [
            0x7A, 0x00, 0x01, // movw rr2,#$0001
            0x39, 0x8A, 0xA0, 0x00, // mov $A000(rr2),r1
            0x58, 0x03, 0x37, // mov DMDX,#$03
            0x58, 0x00, 0x38, // mov DMDY,#$00
            0x58, 0x08, 0x39, // mov DMX2,#$08
            0x58, 0x02, 0x3D, // mov DMVP,#$02
            0x58, 0xE4, 0x3B, // mov DMPL,#$E4
            0x58, 0x81, 0x34, // mov DMC,#$81
            0xF1, // halt
        ];
        let pc = 0x1020
            + code
                .windows(3)
                .position(|bytes| bytes == [0x58, 0x81, 0x34])
                .unwrap() as u16;
        let mut internal = [0; INTERNAL_SIZE];
        internal[0x20..0x20 + code.len()].copy_from_slice(&code);
        let bios = Bios::from_bytes(&internal, &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::new(bios);
        system.machine.bus.vram[0] = 0x1B;
        (system, pc)
    }

    #[test]
    fn tracing_captures_cpu_writes_dma_pixels_and_arming_pc_without_changing_state() {
        let (mut plain, _) = program_system();
        let (mut traced, pc) = program_system();
        traced.set_graphics_tracing(true);
        for _ in 0..12 {
            plain.step();
            traced.step();
            assert_eq!(traced.save_state(), plain.save_state());
        }

        let frame = traced.machine.bus.graphics_trace().unwrap().current();
        assert_eq!(frame.number, 1);
        assert!(!frame.partial);
        assert_eq!(frame.blits.len(), 1);
        let blit = &frame.blits[0];
        assert_eq!(blit.start_pc, Some(pc));
        assert_eq!(blit.source.region, DmaRegion::Vram);
        assert_eq!(blit.source.address(), 0);
        assert_eq!(blit.source.stride, 40);
        assert_eq!(blit.destination.region, DmaRegion::Vram);
        assert_eq!(blit.destination.address(), VRAM_PAGE_SIZE + 2);
        assert_eq!((blit.width, blit.height), (4, 1));
        assert_eq!(blit.palette, 0xE4);
        assert!(!blit.transparent_zero);
        assert_eq!(blit.pixels.as_deref(), Some([0, 1, 2, 3].as_slice()));
        assert_eq!(
            blit.destination_bounds[1],
            Some(PixelBounds {
                min_x: 0,
                min_y: 8,
                max_x: 0,
                max_y: 11,
            })
        );
        for pixel in 0..4 {
            assert_eq!(frame.vram_write_flags(1, pixel), Some(CPU_WRITE));
            assert_eq!(
                frame.vram_write_flags(VRAM_PAGE_SIZE + 2, pixel),
                Some(DMA_WRITE)
            );
        }
        assert_eq!(frame.vram_write_flags(0, 0), Some(0));
        assert_eq!(frame.vram_write_flags(VRAM_SIZE, 0), None);
        assert_eq!(frame.vram_write_flags(0, 4), None);

        assert_eq!(traced.run_frame(), plain.run_frame());
        assert_eq!(traced.save_state(), plain.save_state());
        let trace = traced.machine.bus.graphics_trace().unwrap();
        assert_eq!(trace.completed().unwrap().blits.len(), 1);
        assert!(trace.current().blits.is_empty());
        assert_eq!(trace.current().number, 2);
    }

    #[test]
    fn dma_records_bank_wrapping_transparency_palette_and_reversed_rows() {
        let (mut system, _) = program_system();
        system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
        let rom = &mut system.machine.bus.carts[0].as_mut().unwrap().rom;
        rom[0x43FFF] = 0x03;
        rom[0x40000] = 0x40;
        rom[0x43FBF] = 0x02;
        rom[0x43FC0] = 0xC0;
        system.set_graphics_tracing(true);
        for (reg, value) in [
            (regs::P3, 0x40),
            (regs::DMBR, 0x10),
            (regs::DMX1, 0xFF),
            (regs::DMY1, 0xFF),
            (regs::DMX2, 3),
            (regs::DMY2, 0),
            (regs::DMDX, 2),
            (regs::DMDY, 1),
            (regs::DMPL, 0x1B),
            (regs::DMC, 0x92),
        ] {
            system.machine.bus.write(reg, value);
        }
        system.machine.bus.handle_dma();
        let frame = system.machine.bus.graphics_trace().unwrap().current();
        let blit = &frame.blits[0];
        assert_eq!(blit.source.region, DmaRegion::CartridgeRom(0));
        assert_eq!(blit.source.base, 0x40000);
        assert_eq!(blit.source.address(), 0x43FFF);
        assert_eq!(blit.source.mask, 0x3FFF);
        assert_eq!(blit.source.stride, 64);
        assert!(blit.reverse_source_y);
        assert!(!blit.reverse_source_x);
        assert!(blit.transparent_zero);
        assert_eq!(blit.start_pc, None);
        assert_eq!(
            blit.pixels.as_deref(),
            Some([0, 2, TRANSPARENT_PIXEL, 1, 0, TRANSPARENT_PIXEL].as_slice())
        );
        assert_eq!(frame.vram_write_flags(0, 3), Some(DMA_WRITE));
        assert_eq!(frame.vram_write_flags(1, 0), Some(DMA_WRITE));
        assert_eq!(frame.vram_write_flags(1, 1), Some(0));
        assert_eq!(frame.vram_write_flags(40, 3), Some(DMA_WRITE));
        assert_eq!(frame.vram_write_flags(41, 0), Some(DMA_WRITE));
        assert_eq!(system.machine.bus.vram[0] & 3, 0);
        assert_eq!(system.machine.bus.vram[1] >> 6, 2);

        system.machine.bus.carts[0].as_mut().unwrap().rom[0x43FFF] = 0;
        assert_eq!(
            system.machine.bus.graphics_trace().unwrap().current().blits[0]
                .pixels
                .as_ref()
                .unwrap()[0],
            0
        );
    }

    #[test]
    fn dma_surfaces_cover_extended_ram_kernel_and_vram_with_their_actual_strides() {
        let (mut system, _) = program_system();
        system.machine.bus.ext_ram[129] = 0x1B;
        system.machine.bus.bios.kernel[0xC081] = 0xE4;
        system.machine.bus.vram[VRAM_PAGE_SIZE + 101] = 0x6C;
        system.set_graphics_tracing(true);
        for (reg, value) in [
            (regs::DMX1, 4),
            (regs::DMY1, 2),
            (regs::DMX2, 0),
            (regs::DMY2, 1),
            (regs::DMDX, 3),
            (regs::DMDY, 0),
            (regs::DMPL, 0xE4),
            (regs::DMVP, 2),
            (regs::DMC, 0x85),
        ] {
            system.machine.bus.write(reg, value);
        }
        system.machine.bus.handle_dma();
        system.machine.bus.write(regs::DMBR, 3);
        system.machine.bus.write(regs::DMC, 0x83);
        system.machine.bus.handle_dma();
        system.machine.bus.write(regs::LCH, 0x20);
        system.machine.bus.write(regs::DMVP, 1);
        system.machine.bus.write(regs::DMC, 0x87);
        system.machine.bus.handle_dma();

        let blits = &system.machine.bus.graphics_trace().unwrap().current().blits;
        assert_eq!(blits.len(), 3);
        assert_eq!(blits[0].source.region, DmaRegion::ExtendedRam);
        assert_eq!(blits[0].source.address(), 129);
        assert_eq!(blits[0].source.stride, 64);
        assert_eq!(blits[0].pixels.as_deref(), Some([0, 1, 2, 3].as_slice()));
        assert_eq!(blits[1].source.region, DmaRegion::KernelRom);
        assert_eq!(blits[1].source.address(), 0xC081);
        assert_eq!(blits[1].pixels.as_deref(), Some([3, 2, 1, 0].as_slice()));
        assert_eq!(blits[2].source.region, DmaRegion::Vram);
        assert_eq!(blits[2].source.address(), VRAM_PAGE_SIZE + 101);
        assert_eq!(blits[2].source.stride, 50);
        assert_eq!(blits[2].destination.region, DmaRegion::ExtendedRam);
        assert_eq!(blits[2].destination.address(), 64);
        assert_eq!(blits[2].destination.stride, 64);
        assert_eq!(blits[2].pixels.as_deref(), Some([1, 2, 3, 0].as_slice()));
        assert_eq!(system.machine.bus.ext_ram[64], 0x6C);
        assert_eq!(blits[2].destination_bounds, [None, None]);
    }

    #[test]
    fn dma_preview_preserves_reversed_pixels_across_a_bank_boundary() {
        let (mut system, _) = program_system();
        system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
        let rom = &mut system.machine.bus.carts[0].as_mut().unwrap().rom;
        rom[0x40000] = 0x40;
        rom[0x43FFF] = 0x0B;
        system.set_graphics_tracing(true);
        for (reg, value) in [
            (regs::P3, 0x40),
            (regs::DMBR, 0x10),
            (regs::DMX1, 0),
            (regs::DMY1, 0),
            (regs::DMDX, 2),
            (regs::DMDY, 0),
            (regs::DMPL, 0xE4),
            (regs::DMC, 0x8B),
        ] {
            system.machine.bus.write(reg, value);
        }
        system.machine.bus.handle_dma();
        let blit = &system.machine.bus.graphics_trace().unwrap().current().blits[0];
        assert!(blit.reverse_source_x);
        assert_eq!(blit.source.address(), 0x40000);
        assert_eq!(blit.pixels.as_deref(), Some([1, 3, 2].as_slice()));
    }

    #[test]
    fn preview_limit_is_reported_without_discarding_frame_metadata() {
        let (mut system, _) = program_system();
        system.set_graphics_tracing(true);
        let frame = system
            .machine
            .bus
            .probes
            .graphics_trace_mut()
            .unwrap()
            .current_mut();
        for _ in 0..256 {
            assert!(frame.preview(256, 256).is_some());
        }
        system.machine.bus.write(regs::DMPL, 0xE4);
        system.machine.bus.write(regs::DMC, 0x81);
        system.machine.bus.handle_dma();
        let frame = system
            .machine
            .bus
            .probes
            .graphics_trace_mut()
            .unwrap()
            .current_mut();
        assert_eq!(frame.omitted_previews, 1);
        assert_eq!(frame.blits.len(), 1);
        assert!(frame.blits[0].pixels.is_none());
        assert_eq!(frame.vram_write_flags(0, 0), Some(DMA_WRITE));
        assert!(frame.blits[0].destination_bounds[0].is_some());
        assert_eq!(frame.preview_pixels, MAX_PREVIEW_PIXELS_PER_FRAME);
        frame.reset(2, false);
        assert!(frame.preview(1, 1).is_some());
        assert_eq!(frame.omitted_previews, 0);
    }

    #[test]
    fn trace_lifecycle_does_not_enter_save_states_and_clears_on_restore_and_reset() {
        let (mut system, _) = program_system();
        let before = system.save_state();
        system.step();
        system.set_graphics_tracing(true);
        assert!(
            system
                .machine
                .bus
                .graphics_trace()
                .unwrap()
                .current()
                .partial
        );
        assert_eq!(system.save_state(), {
            let (mut untraced, _) = program_system();
            untraced.step();
            untraced.save_state()
        });
        system.set_graphics_tracing(true);
        assert!(
            system
                .machine
                .bus
                .graphics_trace()
                .unwrap()
                .current()
                .partial
        );

        for _ in 0..11 {
            system.step();
        }
        assert_eq!(
            system
                .machine
                .bus
                .graphics_trace()
                .unwrap()
                .current()
                .blits
                .len(),
            1
        );
        let revision = system.machine.bus.graphics_trace().unwrap().revision();
        let mut corrupt = before.clone();
        corrupt[0] ^= 0xFF;
        let running_state = system.save_state();
        assert!(system.load_state(&corrupt).is_err());
        assert_eq!(system.save_state(), running_state);
        assert_eq!(
            system.machine.bus.graphics_trace().unwrap().revision(),
            revision
        );
        assert_eq!(
            system
                .machine
                .bus
                .graphics_trace()
                .unwrap()
                .current()
                .blits
                .len(),
            1
        );
        system.load_state(&before).unwrap();
        assert_ne!(
            system.machine.bus.graphics_trace().unwrap().revision(),
            revision
        );
        assert!(
            system
                .machine
                .bus
                .graphics_trace()
                .unwrap()
                .current()
                .blits
                .is_empty()
        );
        assert!(
            system
                .machine
                .bus
                .graphics_trace()
                .unwrap()
                .completed()
                .is_none()
        );
        assert_eq!(system.save_state(), before);
        system.reset();
        assert!(system.machine.bus.graphics_trace().is_some());
        system.power_on();
        assert!(
            !system
                .machine
                .bus
                .graphics_trace()
                .unwrap()
                .current()
                .partial
        );
        system.set_graphics_tracing(false);
        assert!(system.machine.bus.graphics_trace().is_none());
        system.set_graphics_tracing(true);
        assert!(
            system
                .machine
                .bus
                .graphics_trace()
                .unwrap()
                .current()
                .blits
                .is_empty()
        );
    }
}
