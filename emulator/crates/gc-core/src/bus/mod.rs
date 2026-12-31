//! Game.com memory map and SM8521 on-chip peripherals: the bus the CPU sees.
//!
//! Reference model: MAME `gamecom.cpp` / `gamecom_m.cpp` (BSD-3-Clause). The
//! bus never touches the CPU directly; interrupt requests are collected in
//! [`GameComBus::irq_requests`] and applied by [`crate::system::System`].
//!
//! - this file: the bus struct, address decoding, MMU banks and ports
//! - [`dma`]: the blitter (MAME `gamecom_handle_dma`) and its bus contention
//! - [`blit_mask`]: interrupt requests lost while a blit runs masked (opt-in)
//! - [`timers`]: the two prescaled timers, the clock timer and the UART tick
//! - [`input`]: buttons, the touch grid and the key-matrix mux
//! - `probes`: host-only debug state (watches, logs, traces, undo), never
//!   part of machine state

mod blit_mask;
mod dma;
mod input;
mod probes;
mod timers;

pub use blit_mask::BLIT_MASK_CYCLES_PER_KILOPIXEL;
pub(crate) use blit_mask::{BlitMask, Window as BlitWindow};
pub(crate) use dma::MAX_DMA_BUSY;
pub use input::{GRID_COLUMNS, GRID_ROWS, InputMap, InputState, button};
pub(crate) use probes::Probes;
pub use probes::WatchHit;
pub use timers::Timer;
pub(crate) use timers::{
    PERIPHERAL_HZ, TIMER_LIMIT, TIMER_UNITS_PER_CPU_CYCLE, TIMER_UNITS_PER_PERIPHERAL_CYCLE,
    timer_period,
};

use std::cell::OnceCell;

use crate::bios::{Bios, BiosInfo};
use crate::cart::Cart;
use crate::cpu::{Bus, Irq};
use crate::regs;

pub const RAM_SIZE: usize = 0x400;
pub const VRAM_SIZE: usize = 0x4000;
pub const EXT_RAM_SIZE: usize = 0x2000;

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

pub struct GameComBus {
    pub(crate) audio: crate::audio::Audio,
    /// 0x0000-0x03FF: on-chip RAM, including the register area.
    pub(crate) ram: [u8; RAM_SIZE],
    /// 0xA000-0xDFFF: write-only video RAM (two 8 KiB pages).
    pub(crate) vram: Box<[u8; VRAM_SIZE]>,
    /// 0xE000-0xFFFF: extended RAM.
    pub(crate) ext_ram: Box<[u8; EXT_RAM_SIZE]>,
    pub(crate) bios: Bios,
    /// The BIOS's checksums, once asked for: see [`Self::bios_info`].
    bios_info: OnceCell<BiosInfo>,
    pub(crate) carts: [Option<Cart>; 2],
    /// Slot selected by P3 bits 7-6 (MAME `m_cart_ptr`).
    pub(crate) selected_cart: Option<usize>,
    pub(crate) banks: [Bank; 4],
    pub(crate) timers: [Timer; 2],
    /// Link-port UART; the host end is reached through it.
    pub(crate) uart: crate::uart::Uart,
    pub(crate) input: InputState,
    /// Last P1/P2 key-matrix select written by the CPU.
    pub(crate) input_mux: u16,
    /// `input` as of the last P0/P1 latch; a mismatch re-latches on the next read.
    pub(crate) latched_input: InputState,
    /// What the enhancements change in `input` (not saved: rebuilt from
    /// their state).
    pub(crate) input_map: InputMap,
    /// Interrupt lines asserted by peripherals since the last drain (bit n = [`Irq`] n).
    pub(crate) irq_requests: u16,
    /// Clock timer (CLKT) period in CPU cycles, when running.
    pub(crate) clock_timer_period: Option<u64>,
    pub(crate) clock_timer_count: u64,
    /// Cycles not yet passed to the timers, and how many can wait before one
    /// has something to do (see [`timers`]).
    timer_pending: u32,
    timer_slack: u32,
    /// Host-only debug state: watches, logs, traces, provenance, undo.
    pub(crate) probes: Probes,
    /// Machine cycles of estimated DMA transfer time that the CPU has not yet
    /// lost to bus contention (see [`Self::dma_contention`]); 0 when none.
    pub(crate) dma_busy: u32,
    /// Estimated DMA transfer time in machine cycles per 1000 pixels; 0
    /// makes transfers free, as in MAME. Set by [`crate::System`].
    pub(crate) dma_cycles_per_kilopixel: u32,
    /// Requests dropped while a blit runs with lines masked; off unless
    /// [`crate::System::set_blit_irq_loss`] turns it on.
    pub(crate) blit_mask: blit_mask::BlitMask,
    /// Timer matches always set their IR bit (hardware latching) instead of
    /// only when the interrupt would be taken (MAME). Set by [`crate::System`].
    pub(crate) irq_latch: bool,
    /// Power-on keeps extended RAM, as the console's battery does (see
    /// [`crate::System::set_battery_ram`]).
    pub(crate) battery_ram: bool,
    /// One-shot destination offset `(x, y)` in pixels for the next VRAM
    /// blit, clipped to the page; set by an enhancement for presentation
    /// (see [`Self::shift_next_blit`]).
    pub(crate) dma_shift: Option<(i32, i32)>,
    /// A game looking for the BIOS power-off routine does not find it. Set by
    /// [`crate::System::set_auto_power_off_disabled`].
    pub(crate) power_off_hidden: bool,
}

/// The BIOS power-off routine: its CPU address and the kernel bank mapped
/// there. It starts with `clr r0` (`00 00`).
const POWER_OFF: u16 = 0x26C5;
const POWER_OFF_BANK: Bank = Bank {
    source: BankSource::Kernel,
    offset: 0x4000,
};
/// Read in place of the routine's first byte while it is hidden. It makes the
/// instruction `mov r0, #0`, which does the same when the BIOS runs it.
const POWER_OFF_HIDDEN: u8 = 0xC0;

impl GameComBus {
    pub fn new(bios: Bios) -> Self {
        GameComBus {
            audio: crate::audio::Audio::default(),
            ram: [0; RAM_SIZE],
            vram: Box::new([0; VRAM_SIZE]),
            ext_ram: Box::new([0; EXT_RAM_SIZE]),
            bios,
            bios_info: OnceCell::new(),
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
            input_map: InputMap::default(),
            irq_requests: 0,
            clock_timer_period: None,
            clock_timer_count: 0,
            timer_pending: 0,
            timer_slack: 0,
            probes: Probes::default(),
            dma_busy: 0,
            dma_cycles_per_kilopixel: 0,
            blit_mask: blit_mask::BlitMask::default(),
            irq_latch: true,
            battery_ram: false,
            dma_shift: None,
            power_off_hidden: false,
        }
    }

    /// Power-on state of everything except the BIOS and inserted carts.
    pub fn power_on(&mut self) {
        self.ram = [0; RAM_SIZE];
        self.vram.fill(0);
        if !self.battery_ram {
            self.ext_ram.fill(0);
        }
        self.timers = [Timer::default(); 2];
        self.uart_reset();
        self.irq_requests = 0;
        self.clock_timer_period = None;
        self.clock_timer_count = 0;
        self.timer_pending = 0;
        self.timer_slack = 0;
        self.dma_busy = 0;
        self.blit_mask.clear();
        self.probes.clear_hits();
        self.machine_reset();
    }

    /// The UART at reset: idle, transmitter disabled. The CPU's reset write
    /// of 0x42 to URTS can then only set the storage bits 6-7, and its URTT
    /// write sends nothing (see `Uart::write`).
    pub(crate) fn uart_reset(&mut self) {
        self.uart.reset();
        self.ram[regs::URTC as usize] = 0;
        self.ram[regs::URTS as usize] = crate::uart::URTS_TX_EMPTY;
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

    /// On-chip RAM `0000`-`03FF`, register area included.
    pub fn ram(&self) -> &[u8; RAM_SIZE] {
        &self.ram
    }

    /// Both video RAM pages, `A000`-`DFFF`.
    pub fn vram(&self) -> &[u8; VRAM_SIZE] {
        &self.vram
    }

    /// Extended RAM, `E000`-`FFFF`.
    pub fn ext_ram(&self) -> &[u8; EXT_RAM_SIZE] {
        &self.ext_ram
    }

    pub fn bios(&self) -> &Bios {
        &self.bios
    }

    /// The BIOS's identity. [`Bios::info`] checksums the whole ROM, too slow
    /// for each presented frame, so the result is kept.
    pub fn bios_info(&self) -> BiosInfo {
        *self.bios_info.get_or_init(|| self.bios.info())
    }

    /// The carts in slots 0 and 1.
    pub fn carts(&self) -> &[Option<Cart>; 2] {
        &self.carts
    }

    /// Slot selected by P3 bits 7-6.
    pub fn selected_cart(&self) -> Option<usize> {
        self.selected_cart
    }

    /// What the four bank windows at `2000`-`9FFF` map.
    pub fn banks(&self) -> &[Bank; 4] {
        &self.banks
    }

    pub fn timers(&self) -> &[Timer; 2] {
        &self.timers
    }

    /// The link-port UART.
    pub fn uart(&self) -> &crate::uart::Uart {
        &self.uart
    }

    /// The player's pad and stylus state (the game reads it with the
    /// enhancements' [`InputMap`] applied).
    pub fn input(&self) -> &InputState {
        &self.input
    }

    pub fn audio(&self) -> &crate::audio::Audio {
        &self.audio
    }

    /// Interrupt lines asserted by peripherals since the last drain.
    pub fn irq_requests(&self) -> u16 {
        self.irq_requests
    }

    /// Clock timer (CLKT) period in CPU cycles, when running.
    pub fn clock_timer_period(&self) -> Option<u64> {
        self.clock_timer_period
    }

    pub fn clock_timer_count(&self) -> u64 {
        self.clock_timer_count
    }
}

/// Raw mutable access for tests that set up arbitrary state (see
/// [`crate::System::bus_mut`]).
#[cfg(any(test, feature = "test-support"))]
impl GameComBus {
    pub fn ram_mut(&mut self) -> &mut [u8; RAM_SIZE] {
        &mut self.ram
    }

    pub fn vram_mut(&mut self) -> &mut [u8; VRAM_SIZE] {
        &mut self.vram
    }

    pub fn ext_ram_mut(&mut self) -> &mut [u8; EXT_RAM_SIZE] {
        &mut self.ext_ram
    }

    pub fn bios_mut(&mut self) -> &mut Bios {
        self.bios_info.take();
        &mut self.bios
    }

    pub fn carts_mut(&mut self) -> &mut [Option<Cart>; 2] {
        &mut self.carts
    }

    pub fn input_mut(&mut self) -> &mut InputState {
        &mut self.input
    }

    pub fn banks_mut(&mut self) -> &mut [Bank; 4] {
        &mut self.banks
    }
}

impl GameComBus {
    /// What a read of [`POWER_OFF`] gives, where `value` is mapped. Kept out of
    /// `read`, the hottest function: checking it all there cost 20% speed.
    #[cold]
    #[inline(never)]
    fn read_power_off(&self, value: u8) -> u8 {
        // A game can act on Power in the frame it goes down, before the vblank
        // that clears `power_off_hidden`.
        let hidden = self.power_off_hidden
            && self.banks[0] == POWER_OFF_BANK
            && self.input.buttons & button::POWER == 0;
        if hidden { POWER_OFF_HIDDEN } else { value }
    }

    fn request_irq(&mut self, line: Irq) {
        if !self.blit_mask.admit(line) {
            return;
        }
        self.irq_requests |= 1 << line as u8;
    }

    fn cart_rom(&self, slot: usize) -> Option<&[u8]> {
        self.carts[slot].as_ref().map(|c| &c.rom[..])
    }

    fn bank_byte(&self, bank: Bank, offset: u32) -> u8 {
        let off = (bank.offset + offset) as usize;
        let rom: &[u8] = match bank.source {
            BankSource::Kernel => &self.bios.kernel[..],
            BankSource::Cart(slot) => match self.carts.get(slot) {
                Some(Some(cart)) => &cart.rom,
                _ => &[],
            },
        };
        rom.get(off).copied().unwrap_or(0)
    }

    /// `len` bytes of ROM `offset` bytes into the bank an MMU value `bank`
    /// selects (the kernel below `0x20`, else the selected cartridge), or
    /// `None` past the end of the image.
    pub(crate) fn rom_bytes(&self, bank: u8, offset: u32, len: usize) -> Option<&[u8]> {
        let start = (usize::from(bank) << 13).checked_add(offset as usize)?;
        let end = start.checked_add(len)?;
        let rom: &[u8] = if bank < 0x20 {
            &self.bios.kernel[..]
        } else {
            self.cart_rom(self.selected_cart?)?
        };
        rom.get(start..end)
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

    #[inline(never)]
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
                self.uart.port3_written(&self.ram);
            }
            _ => {}
        }
    }

    #[inline(never)]
    fn internal_write(&mut self, addr: u16, mut data: u8) {
        if timers::is_input(addr) {
            self.settle_timers();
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
        if crate::audio::deferred::is_input(addr) && self.ram[addr as usize] != data {
            self.audio.before_change(&self.ram);
        }
        self.ram[addr as usize] = data;
        if addr == regs::P3C {
            self.uart.port3_written(&self.ram);
        }
    }
}

impl Bus for GameComBus {
    // Plain RAM below `P0` and from `SYS` to `PS1`; read probes watch only
    // the bank windows.
    #[inline(always)]
    fn read_control(&mut self, addr: u16) -> u8 {
        self.ram[usize::from(addr)]
    }

    #[inline(always)]
    fn write_control(&mut self, addr: u16, val: u8) {
        if self.probes.active() {
            self.probe_write(addr, val);
        }
        self.ram[usize::from(addr)] = val;
    }

    #[inline]
    fn read(&mut self, addr: u16) -> u8 {
        // Code and data, nearly every read: only registers have side effects.
        if addr >= 0x0080 {
            let value = self.peek(addr);
            if self.probes.active() {
                self.probe_read(addr);
            }
            return if addr == POWER_OFF { self.read_power_off(value) } else { value };
        }
        // The key matrix is live: input that changes while the select lines
        // stay put (e.g. Power during the BIOS auto-off wait) must still show.
        if matches!(addr, regs::P0 | regs::P1) && self.game_input() != self.latched_input {
            self.handle_input_mux(self.input_mux);
        }
        let value = self.peek(addr);
        if matches!(addr, regs::URTR | regs::URTS) {
            crate::uart::Uart::read(&mut self.ram, addr);
        }
        value
    }

    #[inline]
    fn peek(&self, addr: u16) -> u8 {
        match addr {
            // The bank windows first: code, so most reads.
            0x2000..=0x9FFF => {
                let i = ((addr - 0x2000) >> 13) as usize;
                self.bank_byte(self.banks[i], (addr & 0x1FFF) as u32)
            }
            regs::P3 => self.uart.read_p3(&self.ram),
            0x0000..=0x03FF => self.ram[addr as usize],
            0x0400..=0x0FFF => 0,
            0x1000..=0x1FFF => self.bios.internal[(addr - 0x1000) as usize],
            // Write-only; reads return 0 (MAME notes Lost World relies on this).
            0xA000..=0xDFFF => 0,
            0xE000..=0xFFFF => self.ext_ram[(addr - 0xE000) as usize],
        }
    }

    fn write(&mut self, addr: u16, val: u8) {
        if self.probes.active() {
            self.probe_write(addr, val);
        }
        match addr {
            0x0014..=0x0017 => self.pio_write(addr, val),
            0x0020..=0x007F => self.internal_write(addr, val),
            0x0000..=0x03FF => self.ram[addr as usize] = val,
            0xA000..=0xDFFF => self.vram[(addr - 0xA000) as usize] = val,
            0xE000..=0xFFFF => self.ext_ram[(addr - 0xE000) as usize] = val,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::timers::TIMER_UNITS_PER_CPU_CYCLE;
    use super::*;
    use crate::bios::{INTERNAL_SIZE, KERNEL_SIZE};

    #[test]
    fn the_kept_bios_identity_follows_a_changed_bios() {
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &vec![0; KERNEL_SIZE]).unwrap();
        let mut bus = GameComBus::new(bios);
        let before = bus.bios_info();
        assert_eq!(before, bus.bios().info());
        bus.bios_mut().kernel[0] = 1;
        assert_ne!(bus.bios_info(), before);
        assert_eq!(bus.bios_info(), bus.bios().info());
    }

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
    fn the_game_reads_input_through_the_enhancements_map() {
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &vec![0; KERNEL_SIZE]).unwrap();
        let mut bus = GameComBus::new(bios);
        bus.input.stylus = Some((0, 0));
        bus.input_map = InputMap {
            hold: button::A,
            hide_stylus: true,
        };
        // Button row (mux 7FFF): A is bit 7 of P0, active low.
        bus.write(regs::P1, 0xFF);
        bus.write(regs::P2, 0x7F);
        assert_eq!(bus.read(regs::P0) & 0x80, 0, "A held by the map");
        // Touch column 0 (mux FFFB): no row pulled low.
        bus.write(regs::P1, 0xFB);
        bus.write(regs::P2, 0xFF);
        assert_eq!(bus.read(regs::P0), 0xFF, "stylus hidden");
        // The player's own input is left as the frontend set it.
        assert_eq!(bus.input().buttons, 0);
        assert_eq!(bus.input().stylus, Some((0, 0)));

        bus.input_map = InputMap::default();
        assert_eq!(bus.read(regs::P0), 0xFE, "a map change shows without a new mux write");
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
    fn a_masked_blit_keeps_one_timer1_request_for_its_window() {
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &vec![0; KERNEL_SIZE]).unwrap();
        let mut bus = GameComBus::new(bios);
        bus.blit_mask.set_host(true);
        // Timer1 requests every 1132.46 CPU cycles, as in the test above.
        bus.write(regs::TM1D, 1);
        bus.write(regs::TM1C, 0x81);
        // The kernel blit routine: only DMA enabled, interrupts off.
        bus.ram[regs::IE0 as usize] = 0x80;
        bus.ram[regs::PS1 as usize] = 0;
        bus.open_blit_mask(12_000); // a 3,600-cycle window
        let tim1 = 1 << Irq::Tim1 as u8;
        let mut seen = Vec::new();
        for _ in 0..5 {
            bus.tick_timers(1133);
            seen.push(bus.irq_requests & tim1 != 0);
            bus.irq_requests = 0;
        }
        assert_eq!(seen, [true, false, false, false, true]);
    }

    #[test]
    fn write_log_records_all_matching_writes_without_changing_first_hit() {
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &vec![0; KERNEL_SIZE]).unwrap();
        let mut bus = GameComBus::new(bios);
        bus.probes.set_watches(vec![(regs::SGDA, regs::SGDA)]);
        bus.probes.set_write_log(true);

        bus.write(regs::SGDA, 0x31);
        bus.write(regs::SGDA, 0x72);

        assert_eq!(
            bus.probes.watch_hit(),
            Some(WatchHit {
                addr: regs::SGDA,
                value: 0x31
            })
        );
        assert_eq!(
            bus.probes.take_write_log(),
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
