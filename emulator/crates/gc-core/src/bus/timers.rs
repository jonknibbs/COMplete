//! The two prescaled timers, the clock timer (CLKT) and the UART tick.

use super::GameComBus;
use crate::cpu::Irq;
use crate::regs;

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timer {
    pub enabled: bool,
    pub prescale_max: u32,
    pub prescale_count: u32,
    pub upcounter_max: u8,
}

impl GameComBus {
    /// Timer progress units between timer `i`'s interrupts, while it runs.
    pub(crate) fn timer_interrupt_units(&self, i: usize) -> Option<u64> {
        let timer = &self.timers[i];
        (timer.enabled && timer.upcounter_max > 0)
            .then(|| u64::from(timer.prescale_max) * u64::from(timer.upcounter_max))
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
        self.blit_mask.elapse(cycles);
    }
}
