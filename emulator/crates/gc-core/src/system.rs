//! The whole machine: CPU + bus + frame timing + LCD rendering.

use crate::bios::Bios;
use crate::cart::Cart;
use crate::cpu::{Cpu, Irq, StepInfo};
use crate::graphics::GraphicsTrace;
use crate::memory::{Bank, BankSource, GameComBus};
use crate::patches::MAX_HELD_FRAMES;
use crate::regs;

/// 11.0592 MHz crystal / 2.
pub const CPU_HZ: u64 = 5_529_600;
/// Refresh rate in micro-hertz (59.732155 Hz, as in MAME).
pub const REFRESH_UHZ: u64 = 59_732_155;
pub const SCREEN_WIDTH: usize = 200;
pub const SCREEN_HEIGHT: usize = 160;

/// MAME palette pens: 0 = black .. 4 = white (RGB).
pub const PENS: [[u8; 3]; 5] = [
    [0x00, 0x00, 0x00],
    [0x0F, 0x4F, 0x2F],
    [0x6F, 0x8F, 0x4F],
    [0x8F, 0xCF, 0x8F],
    [0xDF, 0xFF, 0x8F],
];

/// LCD pen indices for the four packed pixel values.
pub fn lcd_palette(lcdc: u8) -> [u8; 4] {
    match lcdc & 0x30 {
        0x00 => [4, 3, 2, 0],
        0x10 | 0x20 => [4, 3, 1, 0],
        _ => [4, 2, 1, 0],
    }
}

/// CPU cycle at which vblank `n` (1-based) fires.
pub(crate) fn vblank_cycle(n: u64) -> u64 {
    n * CPU_HZ * 1_000_000 / REFRESH_UHZ
}

/// Why [`System::run_until`] stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// The requested cycle / frame boundary was reached.
    Done,
    Breakpoint(u16),
    WriteWatch {
        pc: u16,
        addr: u16,
        value: u8,
    },
    UnknownOpcode {
        pc: u16,
        op: u8,
    },
}

/// A patch [`crate::patches::DisplayHold`] resolved to a bank window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HoldPoint {
    window: usize,
    bank: Bank,
    entry: u16,
}

/// A display hold in progress: the routine was entered with this stack pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActiveHold {
    sp: u16,
    since_frame: u64,
}

pub struct System {
    pub cpu: Cpu,
    pub bus: GameComBus,
    /// Total CPU cycles since power-on.
    pub cycles: u64,
    /// Number of vblanks so far.
    pub frame: u64,
    /// Pen indices (0-4) of the last completed frame, row-major 200x160.
    pub framebuffer: Box<[u8; SCREEN_WIDTH * SCREEN_HEIGHT]>,
    pub breakpoints: Vec<u16>,
    /// Stop on opcodes whose semantics are unknown.
    pub break_on_unknown: bool,
    /// Rebuilt by [`Self::insert_cart`] and [`Self::eject_cart`].
    display_holds: Vec<HoldPoint>,
    pub(crate) display_hold: Option<ActiveHold>,
}

impl System {
    pub fn new(bios: Bios) -> Self {
        let mut s = System {
            cpu: Cpu::new(),
            bus: GameComBus::new(bios),
            cycles: 0,
            frame: 0,
            framebuffer: Box::new([4; SCREEN_WIDTH * SCREEN_HEIGHT]),
            breakpoints: Vec::new(),
            break_on_unknown: false,
            display_holds: Vec::new(),
            display_hold: None,
        };
        s.power_on();
        s
    }

    /// Inserts a cartridge, replacing any in the slot. Its patches' display
    /// holds take effect immediately; replacing a cartridge with a copy that
    /// only differs in display-hold patches is safe while running.
    pub fn insert_cart(&mut self, slot: usize, cart: Cart) {
        self.bus.carts[slot] = Some(cart);
        self.refresh_display_holds();
    }

    pub fn eject_cart(&mut self, slot: usize) -> Option<Cart> {
        let cart = self.bus.carts[slot].take();
        self.refresh_display_holds();
        cart
    }

    fn refresh_display_holds(&mut self) {
        self.display_hold = None;
        self.display_holds = self
            .bus
            .carts
            .iter()
            .enumerate()
            .filter_map(|(slot, cart)| Some((slot, cart.as_ref()?)))
            .flat_map(|(slot, cart)| {
                cart.patches
                    .iter()
                    .flat_map(|patch| patch.display_holds)
                    .map(move |hold| HoldPoint {
                        window: (hold.entry as usize - 0x2000) / 0x2000,
                        bank: Bank {
                            source: BankSource::Cart(slot),
                            offset: (hold.mmu as u32) << 13,
                        },
                        entry: hold.entry,
                    })
            })
            .collect();
    }

    /// Whether a patch is currently holding the last completed frame on screen.
    pub fn display_hold_active(&self) -> bool {
        self.display_hold.is_some()
    }

    /// Cold boot: clears all RAM, then resets CPU and machine.
    pub fn power_on(&mut self) {
        self.bus.power_on();
        self.cpu = Cpu::new();
        self.cpu.reset(&mut self.bus);
        self.cycles = 0;
        self.frame = 0;
        self.framebuffer.fill(4);
        self.display_hold = None;
        self.clear_graphics_trace(false);
    }

    /// Warm reset (RAM contents survive), as MAME's soft reset.
    pub fn reset(&mut self) {
        self.bus.machine_reset();
        self.cpu.reset(&mut self.bus);
        self.display_hold = None;
        self.clear_graphics_trace(true);
    }

    /// Enable or disable host-only DMA and VRAM-write diagnostics.
    pub fn set_graphics_tracing(&mut self, enabled: bool) {
        if enabled {
            if self.bus.graphics_trace.is_none() {
                let partial = self.cycles != vblank_cycle(self.frame);
                self.bus.graphics_trace = Some(GraphicsTrace::new(self.frame + 1, partial));
            }
        } else {
            self.bus.graphics_trace = None;
        }
    }

    pub(crate) fn clear_graphics_trace(&mut self, partial: bool) {
        if let Some(trace) = &mut self.bus.graphics_trace {
            trace.reset(self.frame + 1, partial);
        }
    }

    /// Executes one CPU step, servicing DMA, timers and peripheral IRQs.
    pub fn step(&mut self) -> StepInfo {
        if self.bus.graphics_trace.is_some() {
            self.step_inner::<true>()
        } else {
            self.step_inner::<false>()
        }
    }

    fn step_inner<const TRACE: bool>(&mut self) -> StepInfo {
        if TRACE {
            let trace = self
                .bus
                .graphics_trace
                .as_mut()
                .expect("graphics trace enabled");
            trace.in_cpu_step = true;
            trace.dmc_written = false;
        }
        let info = self.cpu.step(&mut self.bus);
        if TRACE {
            let trace = self
                .bus
                .graphics_trace
                .as_mut()
                .expect("graphics trace enabled");
            trace.in_cpu_step = false;
            if trace.dmc_written && !info.halted {
                trace.start_pc = Some(self.cpu.last_pc);
            }
        }
        if info.halted {
            self.bus.handle_dma();
        }
        self.bus.tick_timers(info.cycles);
        self.bus.audio.tick(info.cycles, &self.bus.ram);
        self.cycles += info.cycles as u64;
        self.flush_irqs();
        if !self.display_holds.is_empty() {
            self.track_display_hold();
        }
        if self.cycles >= vblank_cycle(self.frame + 1) {
            self.vblank();
        }
        info
    }

    fn track_display_hold(&mut self) {
        if let Some(hold) = self.display_hold
            && self.cpu.sp > hold.sp
        {
            self.display_hold = None;
        }
        if self.display_hold.is_some() || self.cpu.halted {
            return;
        }
        let pc = self.cpu.pc;
        let banks = &self.bus.banks;
        if self
            .display_holds
            .iter()
            .any(|p| p.entry == pc && banks[p.window] == p.bank)
        {
            self.display_hold = Some(ActiveHold {
                sp: self.cpu.sp,
                since_frame: self.frame,
            });
        }
    }

    fn flush_irqs(&mut self) {
        let mut pending = std::mem::take(&mut self.bus.irq_requests);
        while pending != 0 {
            let line = pending.trailing_zeros() as u8;
            pending &= pending - 1;
            let irq = match line {
                1 => Irq::Dma,
                2 => Irq::Tim0,
                5 => Irq::Lcdc,
                6 => Irq::Tim1,
                7 => Irq::Ck,
                _ => continue,
            };
            self.cpu.set_irq(&mut self.bus, irq, true);
        }
    }

    fn vblank(&mut self) {
        self.frame += 1;
        let held = self
            .display_hold
            .is_some_and(|hold| self.frame - hold.since_frame <= MAX_HELD_FRAMES);
        if !held {
            self.render();
        }
        if let Some(trace) = &mut self.bus.graphics_trace {
            trace.finish_frame(self.frame);
        }
        self.cpu.set_irq(&mut self.bus, Irq::Lcdc, true);
    }

    /// Runs until `target` cycles have elapsed or a debug stop condition occurs.
    pub fn run_until(&mut self, target: u64) -> StopReason {
        let check_bp = !self.breakpoints.is_empty();
        while self.cycles < target {
            let info = self.step();
            if let Some(hit) = self.bus.watch_hit.take() {
                return StopReason::WriteWatch {
                    pc: self.cpu.last_pc,
                    addr: hit.addr,
                    value: hit.value,
                };
            }
            if self.break_on_unknown
                && let Some(op) = info.unknown_opcode
            {
                return StopReason::UnknownOpcode {
                    pc: self.cpu.last_pc,
                    op,
                };
            }
            if check_bp && !self.cpu.halted && self.breakpoints.contains(&self.cpu.pc) {
                return StopReason::Breakpoint(self.cpu.pc);
            }
        }
        StopReason::Done
    }

    /// Runs until the next vblank (one emulated frame).
    pub fn run_frame(&mut self) -> StopReason {
        let target = vblank_cycle(self.frame + 1);
        self.run_until(target)
    }

    /// Renders VRAM into [`Self::framebuffer`] the way MAME's scanline timer does.
    ///
    /// The LCD scans columns: VRAM row `x` (40 bytes) holds the 160 vertical
    /// pixels of screen column `x`, two bits each, MSB first.
    pub fn render(&mut self) {
        let lcdc = self.bus.reg(regs::LCDC);
        if lcdc & 0x80 == 0 {
            self.framebuffer.fill(0);
            return;
        }
        let base = if lcdc & 0x40 != 0 { 0x2000 } else { 0 };
        let pal = lcd_palette(lcdc);
        for x in 0..SCREEN_WIDTH {
            let line = &self.bus.vram[base + 40 * x..base + 40 * x + 40];
            for (i, &p) in line.iter().enumerate() {
                for k in 0..4 {
                    let y = i * 4 + k;
                    self.framebuffer[y * SCREEN_WIDTH + x] = pal[((p >> (6 - 2 * k)) & 3) as usize];
                }
            }
        }
    }

    /// The last frame as packed RGBA8.
    pub fn framebuffer_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(SCREEN_WIDTH * SCREEN_HEIGHT * 4);
        for &pen in self.framebuffer.iter() {
            let [r, g, b] = PENS[pen as usize];
            out.extend_from_slice(&[r, g, b, 0xFF]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_timing_matches_refresh() {
        assert_eq!(vblank_cycle(1), 92_573);
        // 60 seconds worth of frames should land within one frame of 60 * CPU_HZ.
        let frames = 59_732_155 * 60 / 1_000_000;
        let diff = (vblank_cycle(frames) as i64 - (60 * CPU_HZ) as i64).abs();
        assert!(diff < 92_574);
    }
}
