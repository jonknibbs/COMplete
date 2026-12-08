//! The memory browser: decoding any region as pixels at a chosen width.

use super::*;

pub(super) struct Browser {
    pub(super) region: MemoryRegion,
    pub(super) bank: usize,
    pub(super) start: String,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) layout: Layout,
    pub(super) auto_stride: bool,
    pub(super) stride: usize,
    pub(super) pixel_offset: u8,
    pub(super) reverse_x: bool,
    pub(super) reverse_y: bool,
    pub(super) wrap: bool,
    pub(super) wrap_mask: usize,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            region: MemoryRegion::Vram,
            bank: 0,
            start: "0000".to_owned(),
            width: SCREEN_WIDTH,
            height: SCREEN_HEIGHT,
            layout: Layout::ColumnMajor,
            auto_stride: true,
            stride: SCREEN_HEIGHT / 4,
            pixel_offset: 0,
            reverse_x: false,
            reverse_y: false,
            wrap: false,
            wrap_mask: VRAM_PAGE_SIZE - 1,
        }
    }
}

impl Browser {
    pub(super) fn bank_size(&self) -> usize {
        match self.region {
            MemoryRegion::Vram | MemoryRegion::ExtendedRam => VRAM_PAGE_SIZE,
            MemoryRegion::KernelBios | MemoryRegion::Cart1 | MemoryRegion::Cart2 => ROM_BANK_SIZE,
            _ => unreachable!("unsupported graphics browser region"),
        }
    }

    pub(super) fn change_region(&mut self, region: MemoryRegion) {
        self.region = region;
        self.bank = 0;
        self.start = "0000".to_owned();
        self.pixel_offset = 0;
        self.reverse_x = false;
        self.reverse_y = false;
        self.wrap = false;
        self.wrap_mask = self.bank_size() - 1;
    }

    pub(super) fn open_blit(&mut self, blit: &DmaBlit) -> Result<(), String> {
        let region = match blit.source.region {
            DmaRegion::Vram => MemoryRegion::Vram,
            DmaRegion::ExtendedRam => MemoryRegion::ExtendedRam,
            DmaRegion::KernelRom => MemoryRegion::KernelBios,
            DmaRegion::CartridgeRom(0) => MemoryRegion::Cart1,
            DmaRegion::CartridgeRom(1) => MemoryRegion::Cart2,
            DmaRegion::CartridgeRom(slot) => {
                return Err(format!("Unsupported cartridge slot {}.", slot + 1));
            }
        };
        self.change_region(region);
        if !blit.source.base.is_multiple_of(self.bank_size()) {
            return Err("The DMA source is not aligned to a graphics bank.".to_owned());
        }
        self.bank = blit.source.base / self.bank_size();
        self.start = format!("{:04X}", blit.source.start);
        self.width = usize::from(blit.width);
        self.height = usize::from(blit.height);
        self.layout = Layout::RowMajor;
        self.auto_stride = false;
        self.stride = blit.source.stride;
        self.pixel_offset = blit.source_x & 3;
        self.reverse_x = blit.reverse_source_x;
        self.reverse_y = blit.reverse_source_y;
        self.wrap = true;
        self.wrap_mask = blit.source.mask;
        Ok(())
    }

    pub(super) fn start_offset(&self, system: &System) -> Result<usize, String> {
        let size = self.region.len(system);
        if size == 0 {
            return Err(format!("{} is not available.", self.region.label()));
        }
        if self.bank >= size.div_ceil(self.bank_size()) {
            return Err("The selected bank is outside this region.".to_owned());
        }
        let text = self.start.trim();
        let text = text
            .strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
            .unwrap_or(text);
        let start = usize::from_str_radix(text, 16)
            .map_err(|_| "Enter a hexadecimal offset within the selected bank.".to_owned())?;
        let limit = if self.wrap {
            self.wrap_mask
        } else {
            self.bank_size() - 1
        };
        if start > limit {
            return Err(format!(
                "Start offset must be between 0000 and {limit:04X}."
            ));
        }
        Ok(start)
    }

    pub(super) fn pixel(
        &self,
        system: &System,
        start: usize,
        x: usize,
        y: usize,
    ) -> Option<(usize, u8)> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let x = if self.reverse_x {
            -(x as i64)
        } else {
            x as i64
        };
        let y = if self.reverse_y {
            -(y as i64)
        } else {
            y as i64
        };
        let (line, packed) = match self.layout {
            Layout::RowMajor => (y, i64::from(self.pixel_offset) + x),
            Layout::ColumnMajor => (x, i64::from(self.pixel_offset) + y),
        };
        let relative = start as i64 + line * self.stride as i64 + packed.div_euclid(4);
        let relative = if self.wrap {
            relative.rem_euclid((self.wrap_mask + 1) as i64)
        } else {
            relative
        };
        let absolute = (self.bank * self.bank_size()) as i64 + relative;
        let offset = usize::try_from(absolute).ok()?;
        let packed_byte = self.region.read(system, offset)?;
        let shift = 6 - 2 * packed.rem_euclid(4) as u8;
        Some((offset, (packed_byte >> shift) & 3))
    }

    pub(super) fn step_address(&mut self, system: &System, delta: i32) {
        if let Ok(start) = self.start_offset(system) {
            let limit = if self.wrap {
                self.wrap_mask
            } else {
                self.bank_size() - 1
            };
            let next = (start as i64 + i64::from(delta)).clamp(0, limit as i64) as usize;
            self.start = format!("{next:04X}");
        }
    }

    pub(super) fn step_width(&mut self, delta: i32) {
        self.width = (self.width as i32 + delta).clamp(1, MAX_DIMENSION as i32) as usize;
    }

    pub(super) fn update_stride(&mut self) {
        if self.auto_stride {
            let (length, reverse) = match self.layout {
                Layout::ColumnMajor => (self.height, self.reverse_y),
                Layout::RowMajor => (self.width, self.reverse_x),
            };
            let first = i32::from(self.pixel_offset);
            let last = if reverse {
                first - (length as i32 - 1)
            } else {
                first + length as i32 - 1
            };
            self.stride =
                (first.max(last).div_euclid(4) - first.min(last).div_euclid(4) + 1) as usize;
        }
    }
}
