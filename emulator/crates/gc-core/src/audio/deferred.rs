//! Deferred mixing. The sound registers rarely change, so inside a run loop
//! the mixer does not run after every CPU step: cycles add up here and are
//! mixed in one go, which gives the same samples. (The raw mix and default
//! speaker signal are integers, so exactly; enhanced rendering sums floats, so
//! once rounded to a sample.)
//!
//! - A step's cycles are mixed with the registers as the step left them, so
//!   the cycles before it are mixed just before its first sound write
//!   ([`Audio::before_change`]) and its own as soon as it ends.
//! - Every public `System` call that runs the machine ends with
//!   [`Audio::settle`]. The host (save states, settings, pokes) therefore
//!   never sees unmixed cycles, and the first step after it is mixed at once,
//!   whatever the host changed.
//! - Where the output depends on how time is divided into ticks
//!   ([`Audio::follows_steps`]), each step is mixed on its own.

use super::Audio;
use crate::bus::RAM_SIZE;
use crate::regs;

/// Cycles run but not yet mixed.
pub(super) struct Deferred {
    cycles: u32,
    /// The mixer's inputs may have changed: mix the current step on its own.
    changed: bool,
}

impl Default for Deferred {
    fn default() -> Self {
        Deferred { cycles: 0, changed: true }
    }
}

/// Whether the mixer reads the on-chip RAM byte at `addr`: the sound
/// registers and both channels' wave RAM.
pub(crate) fn is_input(addr: u16) -> bool {
    matches!(addr, regs::SGC..=regs::SGDA | regs::SG0W0..=0x7F)
}

impl Audio {
    /// Passes one CPU step's cycles, mixing them now or later.
    pub(crate) fn run(&mut self, cycles: u32, ram: &[u8; RAM_SIZE]) {
        self.deferred.cycles += cycles;
        if self.deferred.changed || self.follows_steps() {
            self.deferred.changed = false;
            // Even with no cycles (an overclocked step can round to none), a
            // tick takes in new periods and volumes.
            let cycles = std::mem::take(&mut self.deferred.cycles);
            self.tick(cycles, ram);
        }
    }

    /// Call before a step changes anything the mixer uses, with `ram` still
    /// unchanged.
    pub(crate) fn before_change(&mut self, ram: &[u8; RAM_SIZE]) {
        self.catch_up(ram);
        self.deferred.changed = true;
    }

    /// Mixes everything run so far, before control returns to the host. The
    /// host may then change any input.
    pub(crate) fn settle(&mut self, ram: &[u8; RAM_SIZE]) {
        self.before_change(ram);
    }

    /// Mixes the cycles not yet mixed.
    pub(crate) fn catch_up(&mut self, ram: &[u8; RAM_SIZE]) {
        let cycles = std::mem::take(&mut self.deferred.cycles);
        if cycles > 0 {
            self.tick(cycles, ram);
        }
    }

    /// Whether the speaker signal depends on where ticks end: a ghost's
    /// steps are heard from the next span, and the renderer weighs a sample
    /// start's changes span by span.
    fn follows_steps(&self) -> bool {
        !self.overlap.idle() || (self.renderer.is_some() && self.speaker.start_left > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::RenderOptions;
    use super::super::overlap::{Cut, STEP_TABLE_SIZE};
    use super::*;

    /// The configurations the output must match in: default, note edges with
    /// mixed samples, and every enhanced rendering option.
    fn configured(which: usize) -> Audio {
        let mut audio = Audio::default();
        audio.set_capture(true);
        audio.set_smooth_note_edges(which > 0);
        audio.set_mix_dac_with_tones(which > 0);
        audio.set_overlap_samples(true);
        if which == 2 {
            audio.set_render_options(RenderOptions {
                band_limited: true,
                interpolate_samples: true,
                smooth_waves: true,
                stereo_width: 60,
            });
        }
        audio
    }

    fn cut() -> Cut {
        let mut table = Box::new([0; STEP_TABLE_SIZE]);
        table.iter_mut().step_by(2).for_each(|step| *step = 9);
        Cut {
            data: vec![0x31; 40],
            high: false,
            shown: 140,
            level: 150,
            context: 0,
            timer_units: None,
            table,
        }
    }

    /// Random steps, some writing sound registers (several in one step, the
    /// same value again, or a value and back) and some cutting a sample off,
    /// give what mixing after every step gives, to the last bit.
    #[test]
    fn deferred_mixing_matches_mixing_every_step() {
        for which in 0..3 {
            let (mut every, mut deferred) = (configured(which), configured(which));
            let mut ram = [0; RAM_SIZE];
            let mut seed = 0x2545_F491_u32;
            let mut random = |n: u32| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed >> 8) % n
            };
            let mut heard = false;
            for step in 0..400_000u32 {
                // Busy stretches of writes, then quiet ones.
                let writes = if step / 5_000 % 2 == 0 && random(30) == 0 { 1 + random(3) } else { 0 };
                for _ in 0..writes {
                    let (addr, value) = match random(8) {
                        0 => (regs::SGC, [0x88, 0x87, 0x83, 0x00, 0x8F][random(5) as usize]),
                        1..=4 => (regs::SGDA, random(256) as u8),
                        5 => (0x40 + random(15) as u16, random(256) as u8),
                        _ => (0x60 + random(32) as u16, random(256) as u8),
                    };
                    assert!(is_input(addr));
                    deferred.before_change(&ram);
                    ram[usize::from(addr)] = value;
                }
                if random(20_000) == 0 {
                    every.add_ghost(cut());
                    deferred.before_change(&ram);
                    deferred.add_ghost(cut());
                }
                // Overclocked steps can round to no machine cycles at all.
                let cycles = random(18);
                every.tick(cycles, &ram);
                deferred.run(cycles, &ram);
                if step % 1_000 == 999 {
                    deferred.settle(&ram);
                    assert_eq!(every.state, deferred.state, "options {which}, step {step}");
                    assert!(every.samples == deferred.samples, "options {which}, step {step}");
                    heard |= every.samples.iter().any(|(_, [left, _])| *left != 0);
                    every.clear_samples();
                    deferred.clear_samples();
                }
            }
            assert!(heard);
        }
    }

    #[test]
    fn quiet_steps_are_mixed_together() {
        let ram = [0; RAM_SIZE];
        let mut audio = Audio::default();
        audio.run(10, &ram);
        assert_eq!(audio.deferred.cycles, 0, "the first step is mixed at once");
        audio.run(10, &ram);
        audio.run(10, &ram);
        assert_eq!(audio.deferred.cycles, 20);
        audio.settle(&ram);
        assert_eq!(audio.deferred.cycles, 0);
    }
}
