//! The blitter (MAME `gamecom_handle_dma`) and the bus contention its
//! transfers cause when DMA timing is on.

use super::GameComBus;
use crate::cpu::Irq;
use crate::graphics_trace::{DmaBlit, DmaRegion, DmaSurface};
use crate::provenance::TagSource;
use crate::regs;

/// Cap on outstanding DMA transfer time: one second of machine cycles.
pub(crate) const MAX_DMA_BUSY: u32 = 5_529_600;

impl GameComBus {
    /// MAME `gamecom_handle_dma`. Only called while the CPU is halted.
    pub fn handle_dma(&mut self) {
        match (self.probes.graphics_trace.is_some(), self.probes.provenance.is_some()) {
            (false, false) => self.handle_dma_impl::<false, false>(),
            (true, false) => self.handle_dma_impl::<true, false>(),
            (false, true) => self.handle_dma_impl::<false, true>(),
            (true, true) => self.handle_dma_impl::<true, true>(),
        }
    }

    fn handle_dma_impl<const TRACE: bool, const TAGS: bool>(&mut self) {
        let r = |a: u16| self.ram[a as usize];
        let dmc = r(regs::DMC);
        if dmc & 0x80 == 0 {
            return;
        }
        #[derive(Clone, Copy)]
        enum Mem {
            Vram(usize),
            Ext,
            Kernel(usize),
            Cart(usize, usize),
        }
        impl Mem {
            fn surface(self, start: usize, mask: usize, stride: usize) -> DmaSurface {
                let (region, base) = match self {
                    Self::Vram(base) => (DmaRegion::Vram, base),
                    Self::Ext => (DmaRegion::ExtendedRam, 0),
                    Self::Kernel(base) => (DmaRegion::KernelRom, base),
                    Self::Cart(slot, base) => (DmaRegion::CartridgeRom(slot), base),
                };
                DmaSurface {
                    region,
                    base,
                    start,
                    mask,
                    stride,
                }
            }
        }
        let overwrite = dmc & 1 != 0;
        let transfer_mode = dmc & 0x06;
        let adjust_x: i32 = if dmc & 0x08 != 0 { -1 } else { 1 };
        let decrement_y = dmc & 0x10 != 0;
        let block_width = r(regs::DMDX) as u16;
        let block_height = r(regs::DMDY) as u16;
        let source_x = r(regs::DMX1);
        let source_y = r(regs::DMY1) as i32;
        let dest_x = r(regs::DMX2);
        let dest_y = r(regs::DMY2) as i32;
        let palette = r(regs::DMPL);
        let mut source_width: i32 = if r(regs::LCH) & 0x20 != 0 { 50 } else { 40 };
        let mut dest_width = source_width;
        let mut source_mask: i32 = 0x1FFF;
        let dest_mask: i32 = 0x1FFF;
        let dmvp = r(regs::DMVP);
        let mut src = Mem::Vram(if dmvp & 1 != 0 { 0x2000 } else { 0 });
        let mut dst = Mem::Vram(if dmvp & 2 != 0 { 0x2000 } else { 0 });
        match transfer_mode {
            0x02 => {
                source_width = 64;
                source_mask = 0x3FFF;
                let dmbr = r(regs::DMBR) as usize;
                if dmbr < 16 {
                    src = Mem::Kernel(dmbr << 14);
                } else if let Some(slot) = self.selected_cart {
                    src = Mem::Cart(slot, dmbr << 14);
                }
            }
            0x04 => {
                source_width = 64;
                src = Mem::Ext;
            }
            0x06 => {
                dest_width = 64;
                dst = Mem::Ext;
            }
            _ => {}
        }

        // Presentation offset (high-refresh enemy motion): move the
        // destination and clip what leaves the page by trimming the source.
        let mut skip = false;
        let (block_width, block_height, source_x, source_y, dest_x, dest_y) =
            match self.dma_shift.take() {
                Some((shift_x, shift_y)) if matches!(dst, Mem::Vram(_)) => {
                    let (limit_x, limit_y) = (dest_width * 4, dest_mask / dest_width);
                    let (mut x, mut y) = (dest_x as i32 + shift_x, dest_y + shift_y);
                    let (mut w, mut h) = (block_width as i32 + 1, block_height as i32 + 1);
                    let (mut sx, mut sy) = (source_x as i32, source_y);
                    if x < 0 {
                        w += x;
                        sx -= x * adjust_x;
                        x = 0;
                    }
                    if y < 0 {
                        h += y;
                        sy += if decrement_y { y } else { -y };
                        y = 0;
                    }
                    w = w.min(limit_x - x);
                    h = h.min(limit_y - y);
                    skip = w <= 0 || h <= 0 || !(0..256).contains(&sx) || !(0..256).contains(&sy);
                    if skip {
                        (
                            block_width,
                            block_height,
                            source_x,
                            source_y,
                            dest_x,
                            dest_y,
                        )
                    } else {
                        (w as u16 - 1, h as u16 - 1, sx as u8, sy, x as u8, y)
                    }
                }
                _ => (
                    block_width,
                    block_height,
                    source_x,
                    source_y,
                    dest_x,
                    dest_y,
                ),
            };

        if TAGS && !skip {
            let rom = match src {
                Mem::Kernel(base) => Some((TagSource::Kernel, base)),
                Mem::Cart(slot, base) => Some((TagSource::Cart(slot), base)),
                _ => None,
            };
            let prov = self.probes.provenance.as_deref_mut().expect("tracking enabled");
            if let Some((source, bank_base)) = rom
                && prov.blits.is_some()
            {
                let routine = prov.dma_routine;
                prov.log_blit(crate::provenance::SourceBlit {
                    source,
                    bank_base,
                    x: source_x,
                    y: source_y as u8,
                    width: block_width + 1,
                    height: block_height + 1,
                    reverse_x: adjust_x < 0,
                    reverse_y: decrement_y,
                    to_ext: matches!(dst, Mem::Ext),
                    dest_x,
                    dest_y: dest_y as u8,
                    routine,
                });
            }
        }

        let read = |bus: &Self, m: Mem, a: usize| -> u8 {
            match m {
                Mem::Vram(base) => bus.vram.get(base + a).copied().unwrap_or(0),
                Mem::Ext => bus.ext_ram.get(a).copied().unwrap_or(0),
                Mem::Kernel(base) => bus.bios.kernel.get(base + a).copied().unwrap_or(0),
                Mem::Cart(slot, base) => bus
                    .cart_rom(slot)
                    .and_then(|c| c.get(base + a).copied())
                    .unwrap_or(0),
            }
        };

        let mut source_current = source_width * source_y + (source_x >> 2) as i32;
        let mut dest_current = dest_width * dest_y + (dest_x >> 2) as i32;
        let mut source_line = source_current;
        let mut dest_line = dest_current;
        let mut source_x_current = (source_x & 3) as i32;
        let mut dest_x_current = (dest_x & 3) as i32;

        let mut captured = if TRACE {
            let trace = self
                .probes
                .graphics_trace
                .as_mut()
                .expect("graphics trace enabled");
            let width = block_width + 1;
            let height = block_height + 1;
            Some(DmaBlit {
                source: src.surface(
                    (source_current as u16 as i32 & source_mask) as usize,
                    source_mask as usize,
                    source_width as usize,
                ),
                destination: dst.surface(
                    (dest_current as u16 as i32 & dest_mask) as usize,
                    dest_mask as usize,
                    dest_width as usize,
                ),
                source_x,
                source_y: source_y as u8,
                destination_x: dest_x,
                destination_y: dest_y as u8,
                width,
                height,
                reverse_source_x: adjust_x < 0,
                reverse_source_y: decrement_y,
                palette,
                transparent_zero: !overwrite,
                start_pc: trace.start_pc,
                pixels: trace.current_mut().preview(width, height),
                destination_bounds: [None, None],
            })
        } else {
            None
        };

        for row in 0..if skip { 0 } else { block_height + 1 } {
            for column in 0..=block_width {
                // MAME uses u16 addresses masked to the bank size.
                let src_addr = (source_current as u16 as i32 & source_mask) as usize;
                let dst_addr = (dest_current as u16 as i32 & dest_mask) as usize;
                let dst_adj = ((dest_x_current as u8 ^ 3) << 1) & 7;
                let src_adj = ((source_x_current as u8 ^ 3) << 1) & 7;
                let pixel = (read(self, src, src_addr) >> src_adj) & 3;
                if overwrite || pixel != 0 {
                    let colour = (palette >> (pixel << 1)) & 3;
                    let slot = match dst {
                        Mem::Vram(base) => self.vram.get_mut(base + dst_addr),
                        Mem::Ext => self.ext_ram.get_mut(dst_addr),
                        _ => None,
                    };
                    if let Some(b) = slot {
                        *b = (*b & !(3 << dst_adj)) | (colour << dst_adj);
                        if TAGS {
                            let prov = self.probes.provenance.as_deref_mut().expect("tracking enabled");
                            let src_pixel = usize::from((6 - src_adj) / 2);
                            let tag = match src {
                                Mem::Kernel(base) => crate::provenance::pixel_tag(
                                    TagSource::Kernel,
                                    base + src_addr,
                                    src_pixel,
                                ),
                                Mem::Cart(slot, base) => crate::provenance::pixel_tag(
                                    TagSource::Cart(slot),
                                    base + src_addr,
                                    src_pixel,
                                ),
                                Mem::Vram(base) => prov.vram_tag(base + src_addr, src_pixel),
                                Mem::Ext => {
                                    prov.ext.get(src_addr * 4 + src_pixel).copied().unwrap_or(0)
                                }
                            };
                            let dst_pixel = usize::from((6 - dst_adj) / 2);
                            let plane = match dst {
                                Mem::Vram(base) => {
                                    prov.vram.get_mut((base + dst_addr) * 4 + dst_pixel)
                                }
                                _ => prov.ext.get_mut(dst_addr * 4 + dst_pixel),
                            };
                            if let Some(t) = plane {
                                *t = tag;
                            }
                        }
                        if TRACE {
                            let blit = captured.as_mut().expect("DMA capture exists");
                            if let Some(pixels) = &mut blit.pixels {
                                pixels[usize::from(row) * usize::from(blit.width)
                                    + usize::from(column)] = colour;
                            }
                            if let Mem::Vram(base) = dst {
                                self.probes.graphics_trace
                                    .as_mut()
                                    .expect("graphics trace enabled")
                                    .current_mut()
                                    .mark_dma_write(
                                        base + dst_addr,
                                        usize::from((6 - dst_adj) / 2),
                                        &mut blit.destination_bounds,
                                    );
                            }
                        }
                    }
                }
                source_x_current += adjust_x;
                if source_x_current & 4 != 0 {
                    source_current += adjust_x;
                    source_x_current &= 3;
                }
                dest_x_current += 1;
                if dest_x_current & 4 != 0 {
                    dest_current += 1;
                    dest_x_current &= 3;
                }
            }
            source_x_current = (source_x & 3) as i32;
            dest_x_current = (dest_x & 3) as i32;
            if decrement_y {
                source_line -= source_width;
            } else {
                source_line += source_width;
            }
            source_current = source_line;
            dest_line += dest_width;
            dest_current = dest_line;
        }

        if TRACE {
            let trace = self
                .probes
                .graphics_trace
                .as_mut()
                .expect("graphics trace enabled");
            trace
                .current_mut()
                .blits
                .push(captured.expect("DMA capture exists"));
            trace.start_pc = None;
        }
        self.ram[regs::DMC as usize] &= 0x7F;
        self.request_irq(Irq::Dma);
        let pixels = (u32::from(block_width) + 1) * (u32::from(block_height) + 1);
        let cost = pixels * self.dma_cycles_per_kilopixel / 1000;
        self.dma_busy = self.dma_busy.saturating_add(cost).min(MAX_DMA_BUSY);
    }

    /// Charges DMA bus contention for a step of `cycles` machine cycles and
    /// returns the extra machine cycles the CPU loses. While transfer time is
    /// outstanding a running CPU gets every other bus cycle, so its step takes
    /// up to twice as long; a halted CPU leaves the bus to the DMA, which then
    /// catches up without a stall.
    pub fn dma_contention(&mut self, cycles: u32, halted: bool) -> u32 {
        let paid = self.dma_busy.min(cycles);
        self.dma_busy -= paid;
        if halted { 0 } else { paid }
    }

    /// Moves the next VRAM blit's destination by `(x, y)` pixels, clipped to
    /// the page. Presentation only; `None` cancels a pending shift.
    pub fn shift_next_blit(&mut self, shift: Option<(i32, i32)>) {
        self.dma_shift = shift;
    }
}
