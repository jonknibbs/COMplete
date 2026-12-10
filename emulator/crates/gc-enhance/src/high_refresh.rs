//! The high-refresh technique shared by the Sonic Jam, Batman and Robin,
//! Williams Arcade Classics and Robotron enhancements.
//!
//! Each game updates their world at a low native rate and draw it in a
//! routine that can run again without advancing the game. With the CPU
//! overclocked, an enhancement:
//!
//! 1. runs the drawing routine again between native updates, as a
//!    [`DrawOnlyCall`]: the bus records its RAM writes and undoes them when
//!    the routine returns, so game logic keeps its native rate;
//! 2. times native updates with a [`TickClock`], and on extra renders draws
//!    moving things part of the way between where the last update left them
//!    and where the next one will ([`offset_back`]), so motion looks smooth.
//!
//! Games paced by a BIOS software timer can time the slide from the timer
//! itself ([`GateTimer`]). What a game draws, and how its routines are
//! recognised, stays in the game's own module.

use gc_core::bus::{Bank, BankSource};
use gc_core::enhance::{GameView, StepCtx};

/// Whether `pc` lies in a bank window (`2000`-`9FFF`) that maps ROM bank
/// `bank` (8 KiB units) of the cartridge in `slot`: the routine at `pc` is
/// the game's, not code that happens to share the address.
pub fn cart_bank_mapped(game: &GameView, slot: usize, pc: u16, bank: u8) -> bool {
    if !(0x2000..0xA000).contains(&pc) {
        return false;
    }
    let window = usize::from((pc - 0x2000) >> 13);
    game.bank(window)
        == (Bank {
            source: BankSource::Cart(slot),
            offset: u32::from(bank) << 13,
        })
}

/// When the game's native updates happen, in machine cycles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TickClock {
    /// Cycle of the last native update.
    pub tick_cycle: Option<u64>,
    /// Cycles between the last two native updates.
    pub period: Option<u64>,
}

impl TickClock {
    /// A native update happened at `cycle`.
    pub fn tick(&mut self, cycle: u64) {
        self.period = self.tick_cycle.map(|last| cycle.saturating_sub(last));
        self.tick_cycle = Some(cycle);
    }

    /// Whether the last two updates were at most `max_period` cycles apart,
    /// so that motion between them can be smoothed.
    pub fn smoothable(&self, max_period: u64) -> bool {
        self.period.is_some_and(|period| period <= max_period)
    }

    /// How far (0.0 to 1.0) `cycle` is from the last update towards the
    /// next, assuming the next comes one period after the last. `None`
    /// without two updates, or when they were more than `max_period` apart.
    pub fn fraction(&self, cycle: u64, max_period: u64) -> Option<f64> {
        let (tick, period) = (self.tick_cycle?, self.period?);
        if period == 0 || period > max_period {
            return None;
        }
        Some(cycle.saturating_sub(tick).min(period) as f64 / period as f64)
    }
}

/// The BIOS software-timer table: three bytes per slot (state, big-endian
/// count). The kernel's tick handler counts every active timer down once per
/// [`TICKS_PER_UNIT`] ticks; `$B4` counts the ticks left until then.
pub const TIMER_TABLE: usize = 0x0150;
pub const TIMER_SLOTS: usize = 8;
pub const TICK_DIVIDER: usize = 0xB4;
pub const TICKS_PER_UNIT: u64 = 10;
/// Plausible periods (machine cycles) between two changes of `$B4`. Gaps
/// outside this range (state loads, pauses) are not used.
pub const TICK_PERIOD_RANGE: std::ops::RangeInclusive<u64> = 2_000..=200_000;

/// Game time as a BIOS software timer gate sees it, from watching `$B4`.
///
/// Games that pace their main loop with a BIOS software timer (Batman and
/// Robin, the Williams Arcade Classics games) update on the first main-loop
/// pass after the timer expires. Watching `$B4` gives the tick period and the
/// last unit boundary, and the timer's slot gives the ticks left, so the time
/// of the next update is known in advance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GateTimer {
    /// `$B4` after the last step, or `None` before the first.
    pub last_count: Option<u8>,
    /// Cycle of the last tick (a change of `$B4`).
    pub last_irq: Option<u64>,
    /// Cycles between the last two ticks that each counted down once.
    pub irq_period: Option<u64>,
    /// Cycle of the last unit boundary (`$B4` reloaded).
    pub last_tick: Option<u64>,
    /// When the current slide started: the tick that opened the update, or
    /// the moment positions were found moved outside an update.
    pub slide_start: Option<u64>,
}

impl GateTimer {
    pub fn observe(&mut self, count: u8, cycle: u64) {
        let Some(last) = self.last_count.replace(count) else {
            return;
        };
        if count == last {
            return;
        }
        if count == last.wrapping_sub(1) {
            if let Some(irq) = self.last_irq {
                let gap = cycle.saturating_sub(irq);
                if TICK_PERIOD_RANGE.contains(&gap) {
                    self.irq_period = Some(gap);
                }
            }
        } else if count > last {
            self.last_tick = Some(cycle);
        }
        self.last_irq = Some(cycle);
    }

    /// Ticks left until the timer whose slot number is in RAM at `slot_addr`
    /// expires: `(count - 1) * 10 + $B4`, 0 if it has expired, `None` if the
    /// slot number is not a slot.
    pub fn remaining(ram: &[u8], slot_addr: usize) -> Option<u64> {
        let slot = usize::from(ram[slot_addr]);
        if slot >= TIMER_SLOTS {
            return None;
        }
        let entry = TIMER_TABLE + 3 * slot;
        let count = u64::from(u16::from_be_bytes([ram[entry + 1], ram[entry + 2]]));
        Some(if ram[entry] == 0 || count == 0 {
            0
        } else {
            (count - 1) * TICKS_PER_UNIT + u64::from(ram[TICK_DIVIDER])
        })
    }

    /// How far (0.0 to 1.0) `cycle` is through the current slide, which ends
    /// when the gate timer (slot number at `slot_addr`) expires. `None` when
    /// unknown or when the slide would be longer than `max_period` cycles.
    pub fn fraction(
        &self,
        ram: &[u8],
        cycle: u64,
        slot_addr: usize,
        max_period: u64,
    ) -> Option<f64> {
        let (start, irq, period) = (self.slide_start?, self.last_irq?, self.irq_period?);
        let remaining = Self::remaining(ram, slot_addr)?;
        if remaining == 0 {
            return Some(1.0);
        }
        let end = irq.checked_add(remaining.checked_mul(period)?)?;
        if end <= start || end - start > max_period {
            return None;
        }
        Some((cycle.saturating_sub(start) as f64 / (end - start) as f64).min(1.0))
    }
}

/// The part of a per-update `step` not yet shown at `fraction` of the way
/// through the update: draw at the new position minus this.
pub fn offset_back(step: i32, fraction: f64) -> i32 {
    (f64::from(step) * (1.0 - fraction)).round() as i32
}

/// A call to one of the game's routines that the enhancement follows from
/// entry to return. A draw-only call's RAM writes are undone when it
/// returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawOnlyCall {
    /// Stack pointer when the routine was entered.
    pub entry_sp: u16,
    pub start_frame: u64,
    pub start_cycle: u64,
    /// RAM writes are recorded and undone on return.
    pub draw_only: bool,
}

impl DrawOnlyCall {
    /// The routine is being entered now; a draw-only call starts recording
    /// RAM writes.
    pub fn begin(ctx: &mut StepCtx, draw_only: bool) -> Self {
        if draw_only {
            ctx.game.begin_undo();
        }
        DrawOnlyCall {
            entry_sp: ctx.cpu.sp,
            start_frame: ctx.frame,
            start_cycle: ctx.cycles,
            draw_only,
        }
    }

    /// More than `max_frames` vblanks have passed since entry: the routine
    /// will not return normally (scene change, stack reset).
    pub fn abandoned(&self, frame: u64, max_frames: u64) -> bool {
        frame > self.start_frame + max_frames
    }

    /// Ends the call. If it `returned`, a draw-only call's writes are undone;
    /// if it was abandoned, its writes are kept and recording stops.
    pub fn finish(self, game: &mut GameView, returned: bool) {
        if self.draw_only {
            if returned {
                game.undo_writes();
            } else {
                game.discard_undo();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_clock_measures_periods_and_fractions() {
        let mut clock = TickClock::default();
        assert_eq!(clock.fraction(0, 1000), None);
        clock.tick(100);
        assert_eq!(clock.fraction(150, 1000), None);
        clock.tick(300);
        assert_eq!(clock.period, Some(200));
        assert!(clock.smoothable(200) && !clock.smoothable(199));
        assert_eq!(clock.fraction(300, 1000), Some(0.0));
        assert_eq!(clock.fraction(350, 1000), Some(0.25));
        assert_eq!(clock.fraction(900, 1000), Some(1.0));
        assert_eq!(clock.fraction(350, 199), None);
    }

    #[test]
    fn gate_timer_predicts_the_next_update() {
        const SLOT_ADDR: usize = 0x021C;
        let mut gate = GateTimer::default();
        // Ticks every 10,000 cycles count $B4 down; a unit boundary reloads it.
        for (count, cycle) in [
            (3, 0),
            (2, 10_000),
            (1, 20_000),
            (10, 30_000),
            (9, 40_000),
            (8, 50_000),
        ] {
            gate.observe(count, cycle);
        }
        assert_eq!(
            (gate.last_tick, gate.irq_period, gate.last_irq),
            (Some(30_000), Some(10_000), Some(50_000))
        );
        gate.slide_start = gate.last_tick;
        let mut ram = vec![0u8; 0x400];
        ram[SLOT_ADDR] = 2;
        let entry = TIMER_TABLE + 3 * 2;
        ram[entry..entry + 3].copy_from_slice(&[1, 0, 1]);
        ram[TICK_DIVIDER] = 8;
        let max = 930_000;
        // The timer expires 8 ticks after the last one, at 130,000.
        assert_eq!(GateTimer::remaining(&ram, SLOT_ADDR), Some(8));
        assert_eq!(gate.fraction(&ram, 50_000, SLOT_ADDR, max), Some(0.2));
        assert_eq!(gate.fraction(&ram, 80_000, SLOT_ADDR, max), Some(0.5));
        // A count of 2 adds a unit of 10 ticks: expiry at 230,000.
        ram[entry + 2] = 2;
        assert_eq!(gate.fraction(&ram, 80_000, SLOT_ADDR, max), Some(0.25));
        assert_eq!(gate.fraction(&ram, 80_000, SLOT_ADDR, 100_000), None);
        // Expired: the update is due, so the slide is complete.
        ram[entry..entry + 3].copy_from_slice(&[0, 0, 0]);
        assert_eq!(gate.fraction(&ram, 80_000, SLOT_ADDR, max), Some(1.0));
        ram[SLOT_ADDR] = 0xFF;
        assert_eq!(GateTimer::remaining(&ram, SLOT_ADDR), None);
    }

    #[test]
    fn offset_back_shrinks_towards_the_new_position() {
        assert_eq!(offset_back(8, 0.0), 8);
        assert_eq!(offset_back(8, 0.25), 6);
        assert_eq!(offset_back(-8, 0.5), -4);
        assert_eq!(offset_back(8, 1.0), 0);
    }
}
