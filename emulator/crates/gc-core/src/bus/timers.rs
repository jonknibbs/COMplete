//! The two prescaled timers, the clock timer (CLKT) and the UART tick.
//!
//! Most CPU steps bring no timer to its next count, so inside a run loop
//! their cycles add up ([`GameComBus::run_timers`]) until one has something to
//! do. The registers and interrupts a game sees are the same. The internal
//! counts lag meanwhile, so code that reads or changes them in the middle of a
//! run calls [`GameComBus::settle_timers`] first; every public `System` call
//! that runs the machine ends with it.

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

/// Whether a write to `addr` changes when a timer or the UART next acts.
pub(super) fn is_input(addr: u16) -> bool {
    matches!(
        addr,
        regs::URTT..=regs::URTC | regs::TM0D | regs::TM1D | regs::TM0C | regs::TM1C | regs::CLKT
    )
}

/// Longest wait, when no timer is running.
const MAX_SLACK: u32 = 1 << 20;

impl GameComBus {
    /// Timer progress units between timer `i`'s interrupts, while it runs.
    pub(crate) fn timer_interrupt_units(&self, i: usize) -> Option<u64> {
        let timer = &self.timers[i];
        (timer.enabled && timer.upcounter_max > 0)
            .then(|| u64::from(timer.prescale_max) * u64::from(timer.upcounter_max))
    }

    /// Passes one step's cycles, letting them wait while nothing can happen.
    #[inline]
    pub(crate) fn run_timers(&mut self, cycles: u32) {
        self.timer_pending += cycles;
        if self.timer_pending >= self.timer_slack {
            let cycles = std::mem::take(&mut self.timer_pending);
            self.tick_timers(cycles);
            self.timer_slack = self.cycles_to_timer_event();
        }
    }

    /// Passes every waiting cycle; the next step is ticked on its own.
    pub(crate) fn settle_timers(&mut self) {
        let cycles = std::mem::take(&mut self.timer_pending);
        self.timer_slack = 0;
        if cycles > 0 {
            self.tick_timers(cycles);
        }
    }

    /// Cycles until a timer next counts; 0 while the UART is busy or a masked
    /// blit's window is open, which follow every step.
    fn cycles_to_timer_event(&self) -> u32 {
        if !self.uart.idle() || self.blit_mask.window().0 != 0 {
            return 0;
        }
        let mut slack = MAX_SLACK;
        for t in self.timers.iter().filter(|t| t.enabled) {
            let left = t.prescale_max.saturating_sub(t.prescale_count);
            slack = slack.min(left.div_ceil(TIMER_UNITS_PER_CPU_CYCLE));
        }
        if let Some(period) = self.clock_timer_period {
            let left = period.saturating_sub(self.clock_timer_count);
            slack = slack.min(left.min(u64::from(MAX_SLACK)) as u32);
        }
        slack
    }

    /// MAME `gamecom_update_timers`, for the cycles of one step or of several in
    /// which nothing happens before the last. The machine calls
    /// [`Self::run_timers`], which decides that.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
    use crate::cpu::Bus;

    /// Random steps, some writing timer, clock and UART registers or opening
    /// a masked blit's window, give the same registers and interrupt requests
    /// after every step as ticking the timers each time, with interrupts
    /// latched as on hardware and dropped while masked as in MAME.
    #[test]
    fn deferred_timers_match_ticking_every_step() {
        for latch in [true, false] {
            compare_deferred_timers(latch);
        }
    }

    fn compare_deferred_timers(latch: bool) {
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &vec![0; KERNEL_SIZE]).unwrap();
        let (mut every, mut deferred) = (GameComBus::new(bios.clone()), GameComBus::new(bios));
        let mut seed = 0x2545_F491_u32;
        let mut random = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) % n
        };
        for bus in [&mut every, &mut deferred] {
            bus.blit_mask.set_host(true);
            bus.irq_latch = latch;
        }
        let (mut requests, mut waited) = (0, 0);
        for step in 0..400_000 {
            if random(400) == 0 {
                let registers = [
                    regs::TM0C, regs::TM0D, regs::TM1C, regs::TM1D, regs::CLKT, regs::URTT, regs::URTC, regs::IE0,
                    regs::IE1, regs::PS0, regs::PS1,
                ];
                let addr = registers[random(registers.len() as u32) as usize];
                let value = random(256) as u8;
                every.write(addr, value);
                deferred.write(addr, value);
            }
            if random(5_000) == 0 {
                let pixels = random(20_000);
                every.open_blit_mask(pixels);
                deferred.open_blit_mask(pixels);
            }
            if random(20_000) == 0 {
                deferred.settle_timers();
                every.uart.send_to_console(&[0x5A]);
                deferred.uart.send_to_console(&[0x5A]);
            }
            // Now and then a long step, so that the clock timer runs out too.
            let cycles = if random(500) == 0 { random(400_000) } else { random(18) };
            every.tick_timers(cycles);
            deferred.run_timers(cycles);
            waited += u32::from(deferred.timer_pending > 0);
            assert!(every.ram == deferred.ram, "registers at step {step}");
            assert_eq!(every.irq_requests, deferred.irq_requests, "requests at step {step}");
            requests |= std::mem::take(&mut every.irq_requests);
            deferred.irq_requests = 0;
            if step % 1_000 == 999 {
                deferred.settle_timers();
                assert_eq!(every.timers, deferred.timers, "timers at step {step}");
                assert_eq!(every.clock_timer_count, deferred.clock_timer_count);
                assert_eq!(every.blit_mask, deferred.blit_mask);
            }
        }
        for line in [Irq::Tim0, Irq::Tim1, Irq::Ck, Irq::Uart] {
            assert_ne!(requests & 1 << line as u8, 0, "{line:?} never requested");
        }
        assert!(waited > 0);
    }
}
