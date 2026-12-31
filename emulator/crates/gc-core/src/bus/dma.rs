//! The blitter (MAME `gamecom_handle_dma`) and the bus contention its
//! transfers cause when DMA timing is on.

use super::GameComBus;
use crate::cpu::Irq;
use crate::graphics_trace::{DmaBlit, DmaRegion, DmaSurface};
use crate::provenance::TagSource;
use crate::regs;

/// Cap on outstanding DMA transfer time: one second of machine cycles.
pub(crate) const MAX_DMA_BUSY: u32 = 5_529_600;

/// Where a transfer reads or writes: a VRAM page, extended RAM, or a 16 KiB
/// bank of kernel or cartridge ROM (each with its base offset).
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

    /// The ROM bank this is, for provenance; `None` for RAM.
    fn rom_source(self) -> Option<(TagSource, usize)> {
        match self {
            Self::Kernel(base) => Some((TagSource::Kernel, base)),
            Self::Cart(slot, base) => Some((TagSource::Cart(slot), base)),
            _ => None,
        }
    }
}

/// One transfer, decoded from the DMA registers.
#[derive(Clone, Copy)]
struct Blit {
    src: Mem,
    dst: Mem,
    /// Pen 0 is copied too; otherwise it is transparent.
    overwrite: bool,
    /// +1, or -1 to read each source row backwards.
    adjust_x: i32,
    decrement_y: bool,
    /// Width and height, minus one.
    block_width: u16,
    block_height: u16,
    source_x: u8,
    source_y: i32,
    dest_x: u8,
    dest_y: i32,
    palette: u8,
    /// Bytes per row, and the address mask, of each side.
    source_width: i32,
    dest_width: i32,
    source_mask: i32,
    dest_mask: i32,
}

impl Blit {
    /// Source and destination are both video RAM, so the transfer can read
    /// pixels it has already written.
    fn within_vram(&self) -> bool {
        matches!((self.src, self.dst), (Mem::Vram(_), Mem::Vram(_)))
    }
}

impl GameComBus {
    /// MAME `gamecom_handle_dma`. Only called while the CPU is halted.
    #[inline(never)]
    pub fn handle_dma(&mut self) {
        match (
            self.probes.graphics_trace.is_some(),
            self.probes.provenance.is_some(),
        ) {
            (false, false) => self.handle_dma_impl::<false, false>(),
            (true, false) => self.handle_dma_impl::<true, false>(),
            (false, true) => self.handle_dma_impl::<false, true>(),
            (true, true) => self.handle_dma_impl::<true, true>(),
        }
    }

    fn handle_dma_impl<const TRACE: bool, const TAGS: bool>(&mut self) {
        let dmc = self.ram[regs::DMC as usize];
        if dmc & 0x80 == 0 {
            return;
        }
        let mut blit = self.decode_dma(dmc);
        let skip = self.apply_dma_shift(&mut blit);
        if TAGS && !skip {
            self.log_dma_source(&blit);
        }
        let source_start = blit.source_width * blit.source_y + i32::from(blit.source_x >> 2);
        let dest_start = blit.dest_width * blit.dest_y + i32::from(blit.dest_x >> 2);
        let mut captured = if TRACE {
            Some(self.capture_dma(&blit, source_start, dest_start))
        } else {
            None
        };
        if skip {
            // Nothing left to draw.
        } else if TRACE || TAGS || blit.within_vram() {
            self.copy_dma::<TRACE, TAGS>(&blit, source_start, dest_start, &mut captured);
        } else {
            self.copy_dma_bytes(&blit, source_start, dest_start);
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
        self.finish_dma(&blit);
    }

    /// Reads the transfer from the DMA registers.
    fn decode_dma(&self, dmc: u8) -> Blit {
        let r = |a: u16| self.ram[a as usize];
        let mut source_width: i32 = if r(regs::LCH) & 0x20 != 0 { 50 } else { 40 };
        let mut dest_width = source_width;
        let mut source_mask: i32 = 0x1FFF;
        let dmvp = r(regs::DMVP);
        let mut src = Mem::Vram(if dmvp & 1 != 0 { 0x2000 } else { 0 });
        let mut dst = Mem::Vram(if dmvp & 2 != 0 { 0x2000 } else { 0 });
        match dmc & 0x06 {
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
        Blit {
            src,
            dst,
            overwrite: dmc & 1 != 0,
            adjust_x: if dmc & 0x08 != 0 { -1 } else { 1 },
            decrement_y: dmc & 0x10 != 0,
            block_width: r(regs::DMDX) as u16,
            block_height: r(regs::DMDY) as u16,
            source_x: r(regs::DMX1),
            source_y: r(regs::DMY1) as i32,
            dest_x: r(regs::DMX2),
            dest_y: r(regs::DMY2) as i32,
            palette: r(regs::DMPL),
            source_width,
            dest_width,
            source_mask,
            dest_mask: 0x1FFF,
        }
    }

    /// Applies a pending presentation offset (high-refresh enemy motion) to a
    /// transfer into VRAM: moves the destination and clips what leaves the
    /// page by trimming the source. Returns true when nothing is left to draw.
    fn apply_dma_shift(&mut self, blit: &mut Blit) -> bool {
        let Some((shift_x, shift_y)) = self.dma_shift.take() else {
            return false;
        };
        if !matches!(blit.dst, Mem::Vram(_)) {
            return false;
        }
        let (limit_x, limit_y) = (blit.dest_width * 4, blit.dest_mask / blit.dest_width);
        let (mut x, mut y) = (blit.dest_x as i32 + shift_x, blit.dest_y + shift_y);
        let (mut w, mut h) = (blit.block_width as i32 + 1, blit.block_height as i32 + 1);
        let (mut sx, mut sy) = (blit.source_x as i32, blit.source_y);
        if x < 0 {
            w += x;
            sx -= x * blit.adjust_x;
            x = 0;
        }
        if y < 0 {
            h += y;
            sy += if blit.decrement_y { y } else { -y };
            y = 0;
        }
        w = w.min(limit_x - x);
        h = h.min(limit_y - y);
        let skip = w <= 0 || h <= 0 || !(0..256).contains(&sx) || !(0..256).contains(&sy);
        if !skip {
            blit.block_width = w as u16 - 1;
            blit.block_height = h as u16 - 1;
            blit.source_x = sx as u8;
            blit.source_y = sy;
            blit.dest_x = x as u8;
            blit.dest_y = y;
        }
        skip
    }

    /// Logs a transfer from ROM for the colour-pack tools, while provenance
    /// tracking keeps a blit log.
    fn log_dma_source(&mut self, blit: &Blit) {
        let prov = self
            .probes
            .provenance
            .as_deref_mut()
            .expect("tracking enabled");
        if let Some((source, bank_base)) = blit.src.rom_source()
            && prov.blits.is_some()
        {
            let routine = prov.dma_routine;
            prov.log_blit(crate::provenance::SourceBlit {
                source,
                bank_base,
                x: blit.source_x,
                y: blit.source_y as u8,
                width: blit.block_width + 1,
                height: blit.block_height + 1,
                reverse_x: blit.adjust_x < 0,
                reverse_y: blit.decrement_y,
                to_ext: matches!(blit.dst, Mem::Ext),
                dest_x: blit.dest_x,
                dest_y: blit.dest_y as u8,
                routine,
            });
        }
    }

    /// The graphics trace's record of a transfer, before its pixels are copied.
    fn capture_dma(&mut self, blit: &Blit, source_start: i32, dest_start: i32) -> DmaBlit {
        let trace = self
            .probes
            .graphics_trace
            .as_mut()
            .expect("graphics trace enabled");
        let width = blit.block_width + 1;
        let height = blit.block_height + 1;
        DmaBlit {
            source: blit.src.surface(
                (source_start as u16 as i32 & blit.source_mask) as usize,
                blit.source_mask as usize,
                blit.source_width as usize,
            ),
            destination: blit.dst.surface(
                (dest_start as u16 as i32 & blit.dest_mask) as usize,
                blit.dest_mask as usize,
                blit.dest_width as usize,
            ),
            source_x: blit.source_x,
            source_y: blit.source_y as u8,
            destination_x: blit.dest_x,
            destination_y: blit.dest_y as u8,
            width,
            height,
            reverse_source_x: blit.adjust_x < 0,
            reverse_source_y: blit.decrement_y,
            palette: blit.palette,
            transparent_zero: !blit.overwrite,
            start_pc: trace.start_pc,
            pixels: trace.current_mut().preview(width, height),
            destination_bounds: [None, None],
        }
    }

    /// Copies the transfer's pixels, two bits each, through the palette.
    #[inline(always)]
    fn copy_dma<const TRACE: bool, const TAGS: bool>(
        &mut self,
        blit: &Blit,
        source_start: i32,
        dest_start: i32,
        captured: &mut Option<DmaBlit>,
    ) {
        let mut source_current = source_start;
        let mut dest_current = dest_start;
        let mut source_line = source_current;
        let mut dest_line = dest_current;
        let mut source_x_current = (blit.source_x & 3) as i32;
        let mut dest_x_current = (blit.dest_x & 3) as i32;

        for row in 0..blit.block_height + 1 {
            for column in 0..=blit.block_width {
                // MAME uses u16 addresses masked to the bank size.
                let src_addr = (source_current as u16 as i32 & blit.source_mask) as usize;
                let dst_addr = (dest_current as u16 as i32 & blit.dest_mask) as usize;
                let dst_adj = ((dest_x_current as u8 ^ 3) << 1) & 7;
                let src_adj = ((source_x_current as u8 ^ 3) << 1) & 7;
                let pixel = (self.dma_read(blit.src, src_addr) >> src_adj) & 3;
                if blit.overwrite || pixel != 0 {
                    let colour = (blit.palette >> (pixel << 1)) & 3;
                    let slot = match blit.dst {
                        Mem::Vram(base) => self.vram.get_mut(base + dst_addr),
                        Mem::Ext => self.ext_ram.get_mut(dst_addr),
                        _ => None,
                    };
                    if let Some(b) = slot {
                        *b = (*b & !(3 << dst_adj)) | (colour << dst_adj);
                        if TAGS {
                            self.tag_dma_pixel(blit, src_addr, src_adj, dst_addr, dst_adj);
                        }
                        if TRACE {
                            let capture = captured.as_mut().expect("DMA capture exists");
                            self.trace_dma_pixel(
                                capture, blit.dst, row, column, colour, dst_addr, dst_adj,
                            );
                        }
                    }
                }
                source_x_current += blit.adjust_x;
                if source_x_current & 4 != 0 {
                    source_current += blit.adjust_x;
                    source_x_current &= 3;
                }
                dest_x_current += 1;
                if dest_x_current & 4 != 0 {
                    dest_current += 1;
                    dest_x_current &= 3;
                }
            }
            source_x_current = (blit.source_x & 3) as i32;
            dest_x_current = (blit.dest_x & 3) as i32;
            if blit.decrement_y {
                source_line -= blit.source_width;
            } else {
                source_line += blit.source_width;
            }
            source_current = source_line;
            dest_line += blit.dest_width;
            dest_current = dest_line;
        }
    }

    /// [`Self::copy_dma`] a destination byte (four pixels) at a time, which is
    /// several times faster. Only for transfers between different memories
    /// (not [`Blit::within_vram`]) with nothing tracing or tagging pixels.
    fn copy_dma_bytes(&mut self, blit: &Blit, source_start: i32, dest_start: i32) {
        let rom: &[u8] = match blit.src {
            Mem::Kernel(base) => self.bios.kernel.get(base..).unwrap_or(&[]),
            Mem::Cart(slot, base) => self.carts[slot]
                .as_ref()
                .and_then(|c| c.rom.get(base..))
                .unwrap_or(&[]),
            _ => &[],
        };
        let (src, dst): (&[u8], &mut [u8]) = match (blit.src, blit.dst) {
            (Mem::Ext, Mem::Vram(to)) => (&self.ext_ram[..], &mut self.vram[to..]),
            (Mem::Vram(from), Mem::Ext) => (&self.vram[from..], &mut self.ext_ram[..]),
            (_, Mem::Vram(to)) => (rom, &mut self.vram[to..]),
            (_, Mem::Ext) => (rom, &mut self.ext_ram[..]),
            _ => return,
        };
        let reverse = blit.adjust_x < 0;
        let read = |at: i32| -> u32 {
            let at = (at as u16 as i32 & blit.source_mask) as usize;
            u32::from(src.get(at).copied().unwrap_or(0))
        };
        // The four pixels from `x` pixels into the source row at `line`.
        let four_pixels = |line: i32, x: i32| -> u8 {
            let (at, shift) = (line + (x >> 2), (x & 3) * 2);
            if shift == 0 {
                read(at) as u8
            } else {
                ((read(at) << 8 | read(at + 1)) >> (8 - shift)) as u8
            }
        };
        // Each pen's palette colour in all four pixels of a byte.
        let colours: [u8; 4] = std::array::from_fn(|pen| ((blit.palette >> (pen * 2)) & 3) * 0x55);
        let width = i32::from(blit.block_width) + 1;
        let lead = i32::from(blit.dest_x & 3);
        let bytes = (lead + width + 3) >> 2;
        let last_pixels = (lead + width - 1) & 3;
        let step = if blit.decrement_y { -blit.source_width } else { blit.source_width };
        let phase = i32::from(blit.source_x & 3);
        for row in 0..i32::from(blit.block_height) + 1 {
            let source_line = source_start + row * step;
            let dest_line = dest_start + row * blit.dest_width;
            for byte in 0..bytes {
                let before = byte * 4 - lead;
                // Four source pixels in destination order.
                let pixels = if reverse {
                    let swapped = four_pixels(source_line, phase - before - 3).rotate_left(4);
                    (swapped & 0x33) << 2 | (swapped >> 2) & 0x33
                } else {
                    four_pixels(source_line, phase + before)
                };
                // The high and low bit of each pixel, in its low bit.
                let (hi, lo) = ((pixels >> 1) & 0x55, pixels & 0x55);
                let mut mask = if blit.overwrite { 0xFF } else { (hi | lo) * 3 };
                if byte == 0 {
                    mask &= 0xFF >> (lead * 2);
                }
                if byte == bytes - 1 {
                    mask &= 0xFFu8 << (6 - last_pixels * 2);
                }
                if mask == 0 {
                    continue;
                }
                let (h, l) = (hi * 3, lo * 3);
                let colour = (!h & !l & colours[0])
                    | (!h & l & colours[1])
                    | (h & !l & colours[2])
                    | (h & l & colours[3]);
                let at = ((dest_line + byte) as u16 as i32 & blit.dest_mask) as usize;
                if let Some(b) = dst.get_mut(at) {
                    *b = (*b & !mask) | (colour & mask);
                }
            }
        }
    }

    /// A byte of a transfer's source; 00 past the end of the memory.
    #[inline(always)]
    fn dma_read(&self, m: Mem, a: usize) -> u8 {
        match m {
            Mem::Vram(base) => self.vram.get(base + a).copied().unwrap_or(0),
            Mem::Ext => self.ext_ram.get(a).copied().unwrap_or(0),
            Mem::Kernel(base) => self.bios.kernel.get(base + a).copied().unwrap_or(0),
            Mem::Cart(slot, base) => self
                .cart_rom(slot)
                .and_then(|c| c.get(base + a).copied())
                .unwrap_or(0),
        }
    }

    /// Gives a copied pixel its source pixel's provenance tag: ROM artwork
    /// gets a tag naming its offset, RAM passes its existing tag along.
    #[inline(always)]
    fn tag_dma_pixel(
        &mut self,
        blit: &Blit,
        src_addr: usize,
        src_adj: u8,
        dst_addr: usize,
        dst_adj: u8,
    ) {
        let prov = self
            .probes
            .provenance
            .as_deref_mut()
            .expect("tracking enabled");
        let src_pixel = usize::from((6 - src_adj) / 2);
        let tag = match blit.src {
            Mem::Kernel(base) => {
                crate::provenance::pixel_tag(TagSource::Kernel, base + src_addr, src_pixel)
            }
            Mem::Cart(slot, base) => {
                crate::provenance::pixel_tag(TagSource::Cart(slot), base + src_addr, src_pixel)
            }
            Mem::Vram(base) => prov.vram_tag(base + src_addr, src_pixel),
            Mem::Ext => prov.ext.get(src_addr * 4 + src_pixel).copied().unwrap_or(0),
        };
        let dst_pixel = usize::from((6 - dst_adj) / 2);
        let plane = match blit.dst {
            Mem::Vram(base) => prov.vram.get_mut((base + dst_addr) * 4 + dst_pixel),
            _ => prov.ext.get_mut(dst_addr * 4 + dst_pixel),
        };
        if let Some(t) = plane {
            *t = tag;
        }
    }

    /// Records a copied pixel in the graphics trace: the blit's preview and,
    /// for VRAM, which pixels of the page it wrote.
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn trace_dma_pixel(
        &mut self,
        capture: &mut DmaBlit,
        dst: Mem,
        row: u16,
        column: u16,
        colour: u8,
        dst_addr: usize,
        dst_adj: u8,
    ) {
        if let Some(pixels) = &mut capture.pixels {
            pixels[usize::from(row) * usize::from(capture.width) + usize::from(column)] = colour;
        }
        if let Mem::Vram(base) = dst {
            self.probes
                .graphics_trace
                .as_mut()
                .expect("graphics trace enabled")
                .current_mut()
                .mark_dma_write(
                    base + dst_addr,
                    usize::from((6 - dst_adj) / 2),
                    &mut capture.destination_bounds,
                );
        }
    }

    /// Ends a transfer: clears the busy bit, raises the DMA interrupt and,
    /// with DMA timing on, charges the transfer's time to the bus. With
    /// blit interrupt loss on, it opens the window in which masked lines
    /// keep one request.
    fn finish_dma(&mut self, blit: &Blit) {
        self.ram[regs::DMC as usize] &= 0x7F;
        self.request_irq(Irq::Dma);
        let pixels = (u32::from(blit.block_width) + 1) * (u32::from(blit.block_height) + 1);
        let cost = pixels * self.dma_cycles_per_kilopixel / 1000;
        self.dma_busy = self.dma_busy.saturating_add(cost).min(MAX_DMA_BUSY);
        self.open_blit_mask(pixels);
    }

    /// Opens the interrupt-loss window for a blit of `pixels` with the
    /// current interrupt masks (see [`super::blit_mask`]).
    pub(crate) fn open_blit_mask(&mut self, pixels: u32) {
        self.settle_timers();
        let (ie0, ie1, ps1) = (self.reg(regs::IE0), self.reg(regs::IE1), self.reg(regs::PS1));
        self.blit_mask.open(pixels, ie0, ie1, ps1);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
    use crate::cart::Cart;

    /// Random transfers between every pair of different memories leave the
    /// same bytes whether copied by pixel or by byte.
    #[test]
    fn copying_by_byte_matches_copying_by_pixel() {
        let mut seed = 0x2545_F491_u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as u8
        };
        let kernel: Vec<u8> = (0..KERNEL_SIZE).map(|_| random()).collect();
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &kernel).unwrap();
        let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
        cart.rom.fill_with(&mut random);
        let (mut by_pixel, mut by_byte) = (GameComBus::new(bios.clone()), GameComBus::new(bios));
        for bus in [&mut by_pixel, &mut by_byte] {
            bus.carts[0] = Some(cart.clone());
            bus.selected_cart = Some(0);
        }
        let mut pairs = std::collections::HashSet::new();
        for transfer in 0..20_000 {
            if transfer % 500 == 0 {
                by_pixel.vram.fill_with(&mut random);
                by_pixel.ext_ram.fill_with(&mut random);
                by_byte.vram.copy_from_slice(&by_pixel.vram[..]);
                by_byte.ext_ram.copy_from_slice(&by_pixel.ext_ram[..]);
            }
            for addr in regs::DMX1..=regs::DMPL {
                by_pixel.ram[usize::from(addr)] = random();
            }
            // Half from the kernel's 16 banks; the highest are past the cart's end.
            let bank = random();
            by_pixel.ram[usize::from(regs::DMBR)] = if transfer % 2 == 0 { bank % 16 } else { bank };
            by_pixel.ram[usize::from(regs::DMVP)] = random();
            by_pixel.ram[usize::from(regs::LCH)] = random();
            // Mostly small, as games draw; sometimes any size.
            if random() % 8 != 0 {
                by_pixel.ram[usize::from(regs::DMDX)] %= 20;
                by_pixel.ram[usize::from(regs::DMDY)] %= 20;
            }
            let blit = by_pixel.decode_dma(random());
            if blit.within_vram() {
                continue;
            }
            let source_start = blit.source_width * blit.source_y + i32::from(blit.source_x >> 2);
            let dest_start = blit.dest_width * blit.dest_y + i32::from(blit.dest_x >> 2);
            by_pixel.copy_dma::<false, false>(&blit, source_start, dest_start, &mut None);
            by_byte.copy_dma_bytes(&blit, source_start, dest_start);
            assert!(
                by_pixel.vram == by_byte.vram && by_pixel.ext_ram == by_byte.ext_ram,
                "transfer {transfer}: {}x{} from ({}, {}) to ({}, {}), reverse {}, up {}",
                blit.block_width + 1, blit.block_height + 1, blit.source_x, blit.source_y,
                blit.dest_x, blit.dest_y, blit.adjust_x < 0, blit.decrement_y,
            );
            pairs.insert((std::mem::discriminant(&blit.src), std::mem::discriminant(&blit.dst)));
        }
        assert_eq!(pairs.len(), 4, "kernel, cart and extended RAM to VRAM, VRAM to extended RAM");
    }
}
