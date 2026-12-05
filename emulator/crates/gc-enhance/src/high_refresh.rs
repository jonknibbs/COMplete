//! The high-refresh technique shared by the Sonic Jam and Batman and Robin
//! enhancements.
//!
//! Both games update their world at a low native rate and draw it in a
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
//! What a game draws, and how its routines are recognised, stays in the
//! game's own module.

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
    fn offset_back_shrinks_towards_the_new_position() {
        assert_eq!(offset_back(8, 0.0), 8);
        assert_eq!(offset_back(8, 0.25), 6);
        assert_eq!(offset_back(-8, 0.5), -4);
        assert_eq!(offset_back(8, 1.0), 0);
    }
}
