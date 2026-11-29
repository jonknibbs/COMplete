//! Game.com memory map and SM8521 on-chip peripherals (MMU, ports, timers, DMA).
//!
//! Reference model: MAME `gamecom.cpp` / `gamecom_m.cpp` (BSD-3-Clause). The
//! bus never touches the CPU directly; interrupt requests are collected in
//! [`GameComBus::irq_requests`] and applied by [`crate::system::System`].

use crate::bios::Bios;
use crate::cart::Cart;
use crate::cpu::{Bus, Irq};
use crate::graphics::{DmaBlit, DmaRegion, DmaSurface, GraphicsTrace};
use crate::provenance::{Provenance, TagSource};
use crate::regs;

pub const RAM_SIZE: usize = 0x400;
pub const VRAM_SIZE: usize = 0x4000;
pub const EXT_RAM_SIZE: usize = 0x2000;
/// Cap on outstanding DMA transfer time: one second of machine cycles.
pub(crate) const MAX_DMA_BUSY: u32 = 5_529_600;

/// Clock of the timers and sound generators, fitted to hardware recordings:
/// the BIOS boot chord, Batman and Robin's music tempo and its equal-tempered
/// A440 note constants all run 1.106x slower than a 5.5296 MHz CPU clock
/// implies, matching a 10 MHz source divided by two.
pub(crate) const PERIPHERAL_HZ: u64 = 5_000_000;
/// Timer progress units: a CPU cycle adds `TIMER_UNITS_PER_CPU_CYCLE`, and a
/// peripheral cycle takes `TIMER_UNITS_PER_PERIPHERAL_CYCLE`.
pub(crate) const TIMER_UNITS_PER_CPU_CYCLE: u32 = 3125;
pub(crate) const TIMER_UNITS_PER_PERIPHERAL_CYCLE: u32 = 3456;
const _: () = assert!(
    crate::system::CPU_HZ * TIMER_UNITS_PER_CPU_CYCLE as u64
        == PERIPHERAL_HZ * TIMER_UNITS_PER_PERIPHERAL_CYCLE as u64
);

/// Timer prescaler periods in peripheral cycles, fitted to hardware
/// recordings rather than taken from the manual: selection 0 is one cycle
/// (BIOS boot PCM pitch) and selections 1-7 are 1024-65536 (Batman and Robin's
/// music tempo). Halving 1-7, as the manual's `fCK/1024`.. divisors with the
/// 11.0592 MHz crystal suggest, plays Batman's music twice as fast as hardware.
pub(crate) const TIMER_LIMIT: [u32; 8] = [1, 1024, 2048, 4096, 8192, 16384, 32768, 65536];

/// `Timer::prescale_max` for a prescaler selection, in timer progress units.
pub(crate) const fn timer_period(select: u8) -> u32 {
    TIMER_LIMIT[(select & 7) as usize] * TIMER_UNITS_PER_PERIPHERAL_CYCLE
}

/// Where a 8 KiB bank window at 0x2000-0x9FFF currently points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BankSource {
    Kernel,
    /// Cartridge slot index (0 or 1).
    Cart(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bank {
    pub source: BankSource,
    pub offset: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timer {
    pub enabled: bool,
    pub prescale_max: u32,
    pub prescale_count: u32,
    pub upcounter_max: u8,
}

/// Buttons, as bit flags. A set bit means "pressed".
pub mod button {
    pub const UP: u16 = 1 << 0;
    pub const DOWN: u16 = 1 << 1;
    pub const LEFT: u16 = 1 << 2;
    pub const RIGHT: u16 = 1 << 3;
    pub const MENU: u16 = 1 << 4;
    pub const PAUSE: u16 = 1 << 5;
    pub const SOUND: u16 = 1 << 6;
    pub const A: u16 = 1 << 7;
    pub const B: u16 = 1 << 8;
    pub const C: u16 = 1 << 9;
    pub const POWER: u16 = 1 << 10;
    pub const D: u16 = 1 << 11;
}

pub const GRID_COLUMNS: usize = 13;
pub const GRID_ROWS: usize = 10;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputState {
    /// [`button`] flags.
    pub buttons: u16,
    /// Touch grid cell `(column 0..13, row 0..10)` being pressed, if any.
    pub stylus: Option<(u8, u8)>,
}

impl InputState {
    /// Maps a screen pixel (200x160) to the 13x10 touch grid (tentative mapping).
    pub fn set_stylus_pixel(&mut self, x: u32, y: u32) {
        let col = (x.min(199) * GRID_COLUMNS as u32 / 200) as u8;
        let row = (y.min(159) * GRID_ROWS as u32 / 160) as u8;
        self.stylus = Some((col, row));
    }

    fn in0(&self) -> u8 {
        !(self.buttons as u8)
    }

    fn in1(&self) -> u8 {
        !((self.buttons >> 8) as u8 & 0x03)
    }

    fn in2(&self) -> u8 {
        !((self.buttons >> 10) as u8 & 0x03)
    }

    /// Active-high row mask for a grid column (MAME `GRID.n`).
    fn grid(&self, column: usize) -> u16 {
        match self.stylus {
            Some((c, r)) if c as usize == column && (r as usize) < GRID_ROWS => 1 << r,
            _ => 0,
        }
    }
}

/// What a write watchpoint caught.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchHit {
    pub addr: u16,
    pub value: u8,
}

pub struct GameComBus {
    pub audio: crate::audio::Audio,
    /// 0x0000-0x03FF: on-chip RAM, including the register area.
    pub ram: [u8; RAM_SIZE],
    /// 0xA000-0xDFFF: write-only video RAM (two 8 KiB pages).
    pub vram: Box<[u8; VRAM_SIZE]>,
    /// 0xE000-0xFFFF: extended RAM.
    pub ext_ram: Box<[u8; EXT_RAM_SIZE]>,
    pub bios: Bios,
    pub carts: [Option<Cart>; 2],
    /// Slot selected by P3 bits 7-6 (MAME `m_cart_ptr`).
    pub selected_cart: Option<usize>,
    pub banks: [Bank; 4],
    pub timers: [Timer; 2],
    /// Link-port UART; the host end is reached through it.
    pub uart: crate::uart::Uart,
    pub input: InputState,
    /// Last P1/P2 key-matrix select written by the CPU.
    pub(crate) input_mux: u16,
    /// `input` as of the last P0/P1 latch; a mismatch re-latches on the next read.
    pub(crate) latched_input: InputState,
    /// Interrupt lines asserted by peripherals since the last drain (bit n = [`Irq`] n).
    pub irq_requests: u16,
    /// Clock timer (CLKT) period in CPU cycles, when running.
    pub clock_timer_period: Option<u64>,
    pub clock_timer_count: u64,
    /// Write watchpoints (inclusive ranges); the first hit is latched in `watch_hit`.
    pub write_watches: Vec<(u16, u16)>,
    pub watch_hit: Option<WatchHit>,
    /// Also buffer every matching write, for instruction-level profilers.
    pub log_all_writes: bool,
    pub write_hits: Vec<WatchHit>,
    /// When set, every CPU read (fetches included) of kernel ROM through the
    /// bank windows appends its kernel offset, for BIOS data-usage tools.
    pub kernel_reads: Option<Vec<u32>>,
    pub(crate) graphics_trace: Option<GraphicsTrace>,
    /// Host-only colour provenance; allocated only while tracking.
    pub(crate) provenance: Option<Box<Provenance>>,
    /// Machine cycles of estimated DMA transfer time that the CPU has not yet
    /// lost to bus contention (see [`Self::dma_contention`]); 0 when none.
    pub(crate) dma_busy: u32,
    /// Estimated DMA transfer time in machine cycles per 1000 pixels; 0
    /// makes transfers free, as in MAME. Set by [`crate::System`].
    pub(crate) dma_cycles_per_kilopixel: u32,
    /// Timer matches always set their IR bit (hardware latching) instead of
    /// only when the interrupt would be taken (MAME). Set by [`crate::System`].
    pub(crate) irq_latch: bool,
    /// Power-on keeps extended RAM, as the console's battery does (see
    /// [`crate::System::set_battery_ram`]).
    pub(crate) battery_ram: bool,
    /// Prior values of general RAM (on-chip `0x80`-`0x3FF` and extended RAM)
    /// written while set (see [`Self::begin_undo`]), so an enhancement can
    /// undo a routine's state changes while keeping what it drew. Writes are
    /// skipped while `undo_paused` (interrupt handlers).
    pub(crate) undo_log: Option<Vec<(u16, u8)>>,
    pub(crate) undo_paused: bool,
    /// One-shot destination offset `(x, y)` in pixels for the next VRAM
    /// blit, clipped to the page; set by an enhancement for presentation
    /// (see [`Self::shift_next_blit`]).
    pub(crate) dma_shift: Option<(i32, i32)>,
}

impl GameComBus {
    pub fn new(bios: Bios) -> Self {
        GameComBus {
            audio: crate::audio::Audio::default(),
            ram: [0; RAM_SIZE],
            vram: Box::new([0; VRAM_SIZE]),
            ext_ram: Box::new([0; EXT_RAM_SIZE]),
            bios,
            carts: [None, None],
            selected_cart: None,
            banks: [Bank {
                source: BankSource::Kernel,
                offset: 0,
            }; 4],
            timers: [Timer::default(); 2],
            uart: crate::uart::Uart::default(),
            input: InputState::default(),
            input_mux: 0,
            latched_input: InputState::default(),
            irq_requests: 0,
            clock_timer_period: None,
            clock_timer_count: 0,
            write_watches: Vec::new(),
            watch_hit: None,
            log_all_writes: false,
            write_hits: Vec::new(),
            kernel_reads: None,
            graphics_trace: None,
            provenance: None,
            dma_busy: 0,
            dma_cycles_per_kilopixel: 0,
            irq_latch: true,
            battery_ram: false,
            undo_log: None,
            undo_paused: false,
            dma_shift: None,
        }
    }

    /// Graphics diagnostics are allocated only while explicitly enabled.
    pub fn graphics_trace(&self) -> Option<&GraphicsTrace> {
        self.graphics_trace.as_ref()
    }

    /// Power-on state of everything except the BIOS and inserted carts.
    pub fn power_on(&mut self) {
        self.ram = [0; RAM_SIZE];
        self.vram.fill(0);
        if !self.battery_ram {
            self.ext_ram.fill(0);
        }
        self.timers = [Timer::default(); 2];
        self.uart.reset();
        // The transmitter is idle at reset; the CPU's reset write of 0x42 can
        // then only set the storage bits 6-7 (see `Uart::write`).
        self.ram[regs::URTS as usize] = crate::uart::URTS_TX_EMPTY;
        self.irq_requests = 0;
        self.clock_timer_period = None;
        self.clock_timer_count = 0;
        self.dma_busy = 0;
        self.watch_hit = None;
        self.write_hits.clear();
        self.machine_reset();
    }

    /// MAME `machine_reset`: all banks to kernel offset 0, no cart selected.
    pub fn machine_reset(&mut self) {
        self.audio.reset();
        self.banks = [Bank {
            source: BankSource::Kernel,
            offset: 0,
        }; 4];
        self.selected_cart = None;
    }

    pub fn reg(&self, addr: u16) -> u8 {
        self.ram[addr as usize]
    }

    fn request_irq(&mut self, line: Irq) {
        self.irq_requests |= 1 << line as u8;
    }

    fn cart_rom(&self, slot: usize) -> Option<&[u8]> {
        self.carts[slot].as_ref().map(|c| &c.rom[..])
    }

    fn bank_byte(&self, bank: Bank, offset: u32) -> u8 {
        let off = (bank.offset + offset) as usize;
        match bank.source {
            BankSource::Kernel => self.bios.kernel.get(off).copied().unwrap_or(0),
            BankSource::Cart(slot) => self
                .cart_rom(slot)
                .and_then(|r| r.get(off).copied())
                .unwrap_or(0),
        }
    }

    fn set_mmu(&mut self, index: usize, data: u8) {
        let offset = (data as u32) << 13;
        if data < 0x20 {
            self.banks[index] = Bank {
                source: BankSource::Kernel,
                offset,
            };
        } else if let Some(slot) = self.selected_cart.filter(|&s| self.carts[s].is_some()) {
            self.banks[index] = Bank {
                source: BankSource::Cart(slot),
                offset,
            };
        }
        // MAME-COMPAT: with no cart selected the bank is left unchanged.
    }

    fn handle_stylus(&mut self, column: usize) {
        let data = self.input.grid(column);
        if data != 0 {
            let y = data ^ 0x3FF;
            self.ram[regs::P0 as usize] = y as u8;
            self.ram[regs::P1 as usize] = (self.ram[regs::P1 as usize] & 0xFC) | (y >> 8) as u8;
        } else {
            self.ram[regs::P0 as usize] = 0xFF;
            self.ram[regs::P1 as usize] |= 3;
        }
    }

    fn handle_input_mux(&mut self, mux: u16) {
        self.input_mux = mux;
        self.latched_input = self.input;
        let (p0, p1) = (regs::P0 as usize, regs::P1 as usize);
        match mux {
            0x7FFF => {
                self.ram[p0] = self.input.in0();
                self.ram[p1] = (self.ram[p1] & 0xFC) | (self.input.in1() & 3);
            }
            0xFFFF => {
                self.ram[p0] = (self.ram[p0] & 0xFC) | (self.input.in2() & 3);
                self.ram[p1] = 0xFF;
            }
            _ => {
                const COLUMNS: [u16; GRID_COLUMNS] = [
                    0xFFFB, 0xFFF7, 0xFFEF, 0xFFDF, 0xFFBF, 0xFF7F, 0xFEFF, 0xFDFF, 0xFBFF, 0xF7FF,
                    0xEFFF, 0xDFFF, 0xBFFF,
                ];
                if let Some(col) = COLUMNS.iter().position(|&m| m == mux) {
                    self.handle_stylus(col);
                }
            }
        }
    }

    fn pio_write(&mut self, addr: u16, data: u8) {
        self.ram[addr as usize] = data;
        match addr {
            regs::P1 | regs::P2 => {
                let mux =
                    self.ram[regs::P1 as usize] as u16 | (self.ram[regs::P2 as usize] as u16) << 8;
                self.handle_input_mux(mux);
            }
            regs::P3 => {
                self.selected_cart = match data & 0xC0 {
                    0x40 => self.carts[0].as_ref().map(|_| 0),
                    0x80 => self.carts[1].as_ref().map(|_| 1),
                    _ => None,
                };
            }
            _ => {}
        }
    }

    fn internal_write(&mut self, addr: u16, mut data: u8) {
        if addr == regs::DMC
            && let Some(trace) = &mut self.graphics_trace
        {
            trace.start_pc = None;
            trace.dmc_written = trace.in_cpu_step && data & 0x80 != 0;
        }
        if addr == regs::DMC
            && let Some(prov) = &mut self.provenance
        {
            prov.dma_routine = prov.writer;
        }
        match addr {
            regs::MMU1..=regs::MMU4 => self.set_mmu((addr - regs::MMU1) as usize, data),
            regs::DMBR => data &= 0x7F,
            regs::URTT..=regs::URTC => {
                let reload = self.timers[0].upcounter_max;
                data = self.uart.write(&mut self.ram, reload, addr, data);
            }
            regs::TM0D | regs::TM1D => {
                self.timers[(addr == regs::TM1D) as usize].upcounter_max = data;
                data = 0;
            }
            regs::TM0C | regs::TM1C => {
                let i = (addr == regs::TM1C) as usize;
                let t = &mut self.timers[i];
                t.enabled = data & 0x80 != 0;
                t.prescale_max = timer_period(data);
                t.prescale_count = 0;
                self.ram[(addr + 1) as usize] = 0;
            }
            regs::CLKT => {
                if data & 0x80 != 0 {
                    let secs = if data & 0x40 != 0 { 60 } else { 1 };
                    self.clock_timer_period = Some(secs * crate::system::CPU_HZ);
                    self.clock_timer_count = 0;
                } else {
                    self.clock_timer_period = None;
                    data &= 0xC0;
                }
            }
            _ => {}
        }
        self.ram[addr as usize] = data;
    }

    /// MAME `gamecom_update_timers`, called with the cycles of every step.
    pub fn tick_timers(&mut self, cycles: u32) {
        let reload = self.timers[0].upcounter_max;
        if self.uart.tick(&mut self.ram, reload, cycles).interrupt {
            self.request_irq(Irq::Uart);
        }
        for i in 0..2 {
            if !self.timers[i].enabled {
                continue;
            }
            let data_reg = if i == 0 { regs::TM0D } else { regs::TM1D } as usize;
            let mut count = self.timers[i].prescale_count as u64
                + cycles as u64 * TIMER_UNITS_PER_CPU_CYCLE as u64;
            while count >= self.timers[i].prescale_max as u64 {
                count -= self.timers[i].prescale_max as u64;
                self.ram[data_reg] = self.ram[data_reg].wrapping_add(1);
                if self.ram[data_reg] >= self.timers[i].upcounter_max {
                    self.ram[data_reg] = 0;
                    let ie = self.reg(if i == 0 { regs::IE0 } else { regs::IE1 }) & 0x40 != 0;
                    let ei = self.reg(regs::PS1) & 0x01 != 0;
                    // MAME-COMPAT: MAME only raises the line when it would be taken,
                    // to avoid flooding the interrupt queue.
                    if self.irq_latch {
                        self.request_irq(if i == 0 { Irq::Tim0 } else { Irq::Tim1 });
                    } else if i == 0 && ie && ei {
                        self.request_irq(Irq::Tim0);
                    } else if i == 1 && ie && ei && self.reg(regs::PS0) & 7 < 4 {
                        self.request_irq(Irq::Tim1);
                    }
                }

                if self.timers[i].prescale_max == 0 {
                    break;
                }
            }
            self.timers[i].prescale_count = count as u32;
        }
        if let Some(period) = self.clock_timer_period {
            self.clock_timer_count += cycles as u64;
            while self.clock_timer_count >= period {
                self.clock_timer_count -= period;
                let clkt = self.reg(regs::CLKT);
                self.ram[regs::CLKT as usize] = (clkt & 0xC0) | (clkt.wrapping_add(1) & 0x3F);
                self.request_irq(Irq::Ck);
            }
        }
    }

    /// MAME `gamecom_handle_dma`. Only called while the CPU is halted.
    pub fn handle_dma(&mut self) {
        match (self.graphics_trace.is_some(), self.provenance.is_some()) {
            (false, false) => self.handle_dma_impl::<false, false>(),
            (true, false) => self.handle_dma_impl::<true, false>(),
            (false, true) => self.handle_dma_impl::<false, true>(),
            (true, true) => self.handle_dma_impl::<true, true>(),
        }
    }

    /// Colour provenance, while tracking is enabled.
    pub fn provenance(&self) -> Option<&Provenance> {
        self.provenance.as_deref()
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
            let prov = self.provenance.as_deref_mut().expect("tracking enabled");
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
                    let color = (palette >> (pixel << 1)) & 3;
                    let slot = match dst {
                        Mem::Vram(base) => self.vram.get_mut(base + dst_addr),
                        Mem::Ext => self.ext_ram.get_mut(dst_addr),
                        _ => None,
                    };
                    if let Some(b) = slot {
                        *b = (*b & !(3 << dst_adj)) | (color << dst_adj);
                        if TAGS {
                            let prov = self.provenance.as_deref_mut().expect("tracking enabled");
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
                                    + usize::from(column)] = color;
                            }
                            if let Mem::Vram(base) = dst {
                                self.graphics_trace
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

    fn check_watch(&mut self, addr: u16, value: u8) {
        if self
            .write_watches
            .iter()
            .any(|&(lo, hi)| (lo..=hi).contains(&addr))
        {
            let hit = WatchHit { addr, value };
            if self.watch_hit.is_none() {
                self.watch_hit = Some(hit);
            }
            if self.log_all_writes {
                self.write_hits.push(hit);
            }
        }
    }
}

impl Bus for GameComBus {
    fn read(&mut self, addr: u16) -> u8 {
        // The key matrix is live: input that changes while the select lines
        // stay put (e.g. Power during the BIOS auto-off wait) must still show.
        if matches!(addr, regs::P0 | regs::P1) && self.input != self.latched_input {
            self.handle_input_mux(self.input_mux);
        }
        let value = self.peek(addr);
        if let Some(log) = &mut self.kernel_reads
            && (0x2000..=0x9FFF).contains(&addr)
        {
            let bank = self.banks[((addr - 0x2000) >> 13) as usize];
            if bank.source == BankSource::Kernel {
                log.push(bank.offset + (addr & 0x1FFF) as u32);
            }
        }
        if matches!(addr, regs::URTR | regs::URTS) {
            crate::uart::Uart::read(&mut self.ram, addr);
        }
        value
    }

    fn peek(&self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x03FF => self.ram[addr as usize],
            0x0400..=0x0FFF => 0,
            0x1000..=0x1FFF => self.bios.internal[(addr - 0x1000) as usize],
            0x2000..=0x9FFF => {
                let i = ((addr - 0x2000) >> 13) as usize;
                self.bank_byte(self.banks[i], (addr & 0x1FFF) as u32)
            }
            // Write-only; reads return 0 (MAME notes Lost World relies on this).
            0xA000..=0xDFFF => 0,
            0xE000..=0xFFFF => self.ext_ram[(addr - 0xE000) as usize],
        }
    }

    fn write(&mut self, addr: u16, val: u8) {
        if !self.write_watches.is_empty() {
            self.check_watch(addr, val);
        }
        match addr {
            0x0014..=0x0017 => self.pio_write(addr, val),
            0x0020..=0x007F => self.internal_write(addr, val),
            0x0000..=0x03FF => {
                if addr >= 0x80 {
                    self.record_undo(addr, self.ram[addr as usize]);
                }
                self.ram[addr as usize] = val;
            }
            0xA000..=0xDFFF => {
                let offset = (addr - 0xA000) as usize;
                self.vram[offset] = val;
                if let Some(trace) = &mut self.graphics_trace
                    && trace.in_cpu_step
                {
                    trace.current_mut().mark_cpu_write(offset);
                }
                if let Some(prov) = &mut self.provenance {
                    prov.mark_cpu_vram(offset);
                }
            }
            0xE000..=0xFFFF => {
                self.record_undo(addr, self.ext_ram[(addr - 0xE000) as usize]);
                self.ext_ram[(addr - 0xE000) as usize] = val;
                if let Some(prov) = &mut self.provenance {
                    prov.mark_cpu_ext((addr - 0xE000) as usize);
                }
            }
            _ => {}
        }
    }
}

impl GameComBus {
    #[inline]
    fn record_undo(&mut self, addr: u16, old: u8) {
        if !self.undo_paused
            && let Some(log) = &mut self.undo_log
        {
            log.push((addr, old));
        }
    }

    /// Starts recording general-RAM writes so they can be undone.
    pub fn begin_undo(&mut self) {
        self.undo_log = Some(Vec::new());
    }

    /// Stops recording and keeps every write made since [`Self::begin_undo`].
    pub fn discard_undo(&mut self) {
        self.undo_log = None;
    }

    /// Moves the next VRAM blit's destination by `(x, y)` pixels, clipped to
    /// the page. Presentation only; `None` cancels a pending shift.
    pub fn shift_next_blit(&mut self, shift: Option<(i32, i32)>) {
        self.dma_shift = shift;
    }

    /// Restores every recorded byte (newest first, so the oldest value wins)
    /// and stops recording.
    pub fn undo_writes(&mut self) {
        let Some(log) = self.undo_log.take() else {
            return;
        };
        for &(addr, old) in log.iter().rev() {
            match addr {
                0x0080..=0x03FF => self.ram[addr as usize] = old,
                0xE000..=0xFFFF => self.ext_ram[(addr - 0xE000) as usize] = old,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::{INTERNAL_SIZE, KERNEL_SIZE};

    #[test]
    fn input_change_reaches_p0_without_a_new_mux_write() {
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &vec![0; KERNEL_SIZE]).unwrap();
        let mut bus = GameComBus::new(bios);
        // BIOS auto-off: select the Power row once, then only poll P0.
        bus.write(regs::P1, 0xFF);
        bus.write(regs::P2, 0xFF);
        assert_eq!(bus.read(regs::P0) & 1, 1);

        bus.input.buttons = button::POWER;
        assert_eq!(
            bus.read(regs::P0) & 1,
            0,
            "Power must wake the auto-off loop"
        );

        bus.input.buttons = 0;
        assert_eq!(bus.read(regs::P0) & 1, 1);
    }

    #[test]
    fn timer1_prescaler_1_counts_every_1024_peripheral_cycles() {
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &vec![0; KERNEL_SIZE]).unwrap();
        let mut bus = GameComBus::new(bios);
        bus.write(regs::TM1D, 1);
        bus.write(regs::TM1C, 0x81);
        bus.ram[regs::IE1 as usize] = 0x40;
        bus.ram[regs::PS1 as usize] = 1;

        // 1024 cycles at 5 MHz are 1132.46 CPU cycles.
        bus.tick_timers(1132);
        assert_eq!(bus.timers[1].prescale_max, 1024 * 3456);
        assert_eq!(bus.irq_requests, 0);

        bus.tick_timers(1);
        assert_ne!(bus.irq_requests & (1 << Irq::Tim1 as u8), 0);
    }

    #[test]
    fn write_log_records_all_matching_writes_without_changing_first_hit() {
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &vec![0; KERNEL_SIZE]).unwrap();
        let mut bus = GameComBus::new(bios);
        bus.write_watches = vec![(regs::SGDA, regs::SGDA)];
        bus.log_all_writes = true;

        bus.write(regs::SGDA, 0x31);
        bus.write(regs::SGDA, 0x72);

        assert_eq!(
            bus.watch_hit,
            Some(WatchHit {
                addr: regs::SGDA,
                value: 0x31
            })
        );
        assert_eq!(
            bus.write_hits,
            [
                WatchHit {
                    addr: regs::SGDA,
                    value: 0x31
                },
                WatchHit {
                    addr: regs::SGDA,
                    value: 0x72
                }
            ]
        );
    }

    #[test]
    fn both_timers_follow_every_prescaler() {
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &vec![0; KERNEL_SIZE]).unwrap();
        let mut bus = GameComBus::new(bios);
        let peripheral_cycles = [1, 1024, 2048, 4096, 8192, 16384, 32768, 65536];
        for (selection, period) in peripheral_cycles.into_iter().enumerate() {
            let units = period * TIMER_UNITS_PER_PERIPHERAL_CYCLE;
            let cpu_cycles = units.div_ceil(TIMER_UNITS_PER_CPU_CYCLE);
            for control in [regs::TM0C, regs::TM1C] {
                bus.write(control + 1, 2);
                bus.write(control, 0x80 | selection as u8);
            }
            bus.tick_timers(cpu_cycles - 1);
            assert_eq!(bus.reg(regs::TM0D), 0);
            assert_eq!(bus.reg(regs::TM1D), 0);
            bus.tick_timers(1);
            assert_eq!(bus.reg(regs::TM0D), 1);
            assert_eq!(bus.reg(regs::TM1D), 1);
            let remainder = cpu_cycles * TIMER_UNITS_PER_CPU_CYCLE - units;
            assert!(bus.timers.iter().all(|t| t.prescale_count == remainder));
        }
    }
}
