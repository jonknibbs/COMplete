//! Overlapping samples (host-only, off by default; PLAN item 27).
//!
//! The console has one DAC, so the Tiger BIOS sample player plays one sample
//! at a time: service 33 (play a sample) stops a busy sample before loading
//! the next, and the first is cut off. With overlap on, the system takes a
//! [`Cut`] of the player's state at that moment (`system::sample_overlap`)
//! and the old sample finishes here as a ghost voice: the rest of its 4-bit
//! ADPCM data, decoded exactly as the player does, mixed into the speaker
//! signal next to the new sample. The machine, the raw mix and save states
//! never see a ghost; ghosts are dropped on reset and state loads.

use super::CPU_CYCLE_PHASE;

/// Most ghosts heard at once; a cut beyond this drops the oldest.
pub(crate) const MAX_GHOSTS: usize = 3;
/// The most of a remainder a ghost plays: about 8 s of sound, which covers
/// a cut-off voice line but ends a long sample a game silenced some other
/// way than a stop (service 34).
pub(crate) const MAX_GHOST_BYTES: usize = 32 * 1024;
/// The player's step table (step, next context) as the decoder indexes it:
/// an 8-bit offset of two-byte entries.
pub(crate) const STEP_TABLE_SIZE: usize = 256;
/// Timer 1 interrupts per output: the player acts on every third.
const TICKS_PER_OUTPUT: u64 = 3;
/// The player's usual rate, for a timer that cannot be read.
const DEFAULT_PERIOD: u64 = super::MASTER_HZ * super::SAMPLE_RATE as u64 / 8_000;

/// The sample player's state when service 33 cuts a sample off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Cut {
    /// The sample's bytes, from the current one to the end.
    pub data: Vec<u8>,
    /// The next code is the current byte's high nibble (`$A8` bit 2).
    pub high: bool,
    /// The DAC value now heard, and the next one (`$B0`).
    pub shown: u8,
    pub level: u8,
    /// The decoder's step context (`r1` of the player's register bank).
    pub context: u8,
    /// Timer 1's period in timer progress units, if it is running.
    pub timer_units: Option<u64>,
    pub table: Box<[u8; STEP_TABLE_SIZE]>,
}

impl Cut {
    /// Phase units between the player's outputs.
    fn period(&self) -> u64 {
        self.timer_units
            .filter(|&units| units > 0)
            .map_or(DEFAULT_PERIOD, |units| {
                TICKS_PER_OUTPUT * units * CPU_CYCLE_PHASE
                    / u64::from(crate::bus::TIMER_UNITS_PER_CPU_CYCLE)
            })
    }
}

/// A cut-off sample finishing on its own.
#[derive(Clone, Debug)]
struct Ghost {
    cut: Cut,
    pos: usize,
    period: u64,
    phase: u64,
}

impl Ghost {
    fn new(cut: Cut) -> Self {
        Ghost { period: cut.period(), cut, pos: 0, phase: 0 }
    }

    /// Writes the next level to the DAC and decodes the one after, as the
    /// player's Timer 1 handler does. Returns false when the sample has
    /// ended: the player stops after decoding the last code, so the value
    /// that decode produced is never heard.
    fn output(&mut self) -> bool {
        let cut = &mut self.cut;
        cut.shown = cut.level;
        let Some(&byte) = cut.data.get(self.pos) else {
            return false;
        };
        let code = if cut.high {
            self.pos += 1;
            byte >> 4
        } else {
            byte & 0x0F
        };
        cut.high = !cut.high;
        let entry = usize::from((code >> 1 & 7 | cut.context) << 1);
        let step = cut.table[entry];
        cut.context = cut.table[entry + 1];
        cut.level = if code & 1 == 0 {
            cut.level.saturating_add(step)
        } else {
            cut.level.saturating_sub(step)
        };
        self.pos < cut.data.len()
    }

    /// Mixer level units, as a DAC value is heard.
    fn heard(&self) -> i64 {
        (i64::from(self.cut.shown) - 128) * 2
    }
}

/// How the ghosts' sum changed since the last span.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum GhostChange {
    None,
    /// A ghost output a new value, this many phase units after its last.
    Step(u64),
    /// A ghost started, ended or was stopped: a jump of this many mixer
    /// level units, to be absorbed, not heard.
    Jump(i64),
}

/// The ghosts' contribution to one span.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GhostSpan {
    /// Their sum, in mixer level units.
    pub level: i64,
    pub change: GhostChange,
}

impl GhostSpan {
    pub(crate) const SILENT: Self = GhostSpan { level: 0, change: GhostChange::None };
}

#[derive(Default)]
pub(crate) struct Overlap {
    /// The host setting.
    pub(crate) enabled: bool,
    /// Asked for by an active enhancement.
    pub(crate) requested: bool,
    ghosts: Vec<Ghost>,
    /// The sum the last span reported.
    heard: i64,
    /// How much of the change since then was ghosts' own output.
    content: i64,
    /// The period of the last ghost output.
    interval: u64,
}

impl Overlap {
    pub(crate) fn active(&self) -> bool {
        self.enabled || self.requested
    }

    /// Finishes `cut` as a ghost, dropping the oldest beyond
    /// [`MAX_GHOSTS`].
    pub(crate) fn add(&mut self, cut: Cut) {
        if cut.data.is_empty() || !self.active() {
            return;
        }
        if self.ghosts.len() == MAX_GHOSTS {
            self.ghosts.remove(0);
        }
        self.ghosts.push(Ghost::new(cut));
    }

    /// The game stopped its sound: the ghosts stop too.
    pub(crate) fn stop(&mut self) {
        self.ghosts.clear();
    }

    /// Drops every ghost and what the speaker heard of them (reset, state
    /// load).
    pub(crate) fn clear(&mut self) {
        self.ghosts.clear();
        self.heard = 0;
        self.content = 0;
    }

    pub(crate) fn idle(&self) -> bool {
        self.ghosts.is_empty() && self.heard == 0
    }

    /// The ghosts' contribution to the coming span. It does not follow the
    /// sound master switch (`SGC` bit 7): games switch it off as each
    /// sample ends, while a ghost goes on as a second DAC would. Pausing
    /// the sound through the BIOS stops the ghosts instead.
    pub(crate) fn span(&mut self) -> GhostSpan {
        let level = self.ghosts.iter().map(Ghost::heard).sum();
        let content = std::mem::take(&mut self.content);
        let jump = level - self.heard - content;
        self.heard = level;
        let change = if jump != 0 {
            GhostChange::Jump(jump)
        } else if content != 0 {
            GhostChange::Step(self.interval)
        } else {
            GhostChange::None
        };
        GhostSpan { level, change }
    }

    /// Moves the ghosts on by `span` phase units.
    pub(crate) fn advance(&mut self, span: u64) {
        let mut content = 0;
        let mut interval = self.interval;
        self.ghosts.retain_mut(|ghost| {
            ghost.phase += span;
            while ghost.phase >= ghost.period {
                ghost.phase -= ghost.period;
                let before = ghost.heard();
                let playing = ghost.output();
                content += ghost.heard() - before;
                interval = ghost.period;
                if !playing {
                    return false;
                }
            }
            true
        });
        self.content += content;
        self.interval = interval;
    }

    /// Every value the ghost of `cut` outputs, in order (for tests).
    #[cfg(test)]
    pub(crate) fn outputs(cut: Cut) -> Vec<u8> {
        let mut ghost = Ghost::new(cut);
        let mut out = Vec::new();
        loop {
            let playing = ghost.output();
            out.push(ghost.cut.shown);
            if !playing {
                return out;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table whose entry `i` steps by `i` and keeps context 0, except
    /// magnitude 7, which moves to context 8 (steps 8-15).
    fn table() -> Box<[u8; STEP_TABLE_SIZE]> {
        let mut table = Box::new([0; STEP_TABLE_SIZE]);
        for index in 0..64 {
            table[2 * index] = index as u8;
            table[2 * index + 1] = if index & 7 == 7 { 8 } else { 0 };
        }
        table
    }

    fn cut(data: Vec<u8>, level: u8) -> Cut {
        Cut {
            data,
            high: false,
            shown: 128,
            level,
            context: 0,
            timer_units: None,
            table: table(),
        }
    }

    #[test]
    fn decodes_low_then_high_nibbles_and_clamps() {
        // Codes: 0x2 (+1), 0x3 (-1), 0xE (+7, context 8), 0x0 (+8).
        let out = Overlap::outputs(cut(vec![0x32, 0x0E], 100));
        // The first output is the pending level; the last decode is not heard.
        assert_eq!(out, vec![100, 101, 100, 107]);
        // Saturates at both ends, as the player's carry and borrow do.
        assert_eq!(Overlap::outputs(cut(vec![0xEE], 250))[1..], [255]);
        assert_eq!(Overlap::outputs(cut(vec![0xFF], 3))[1..], [0]);
    }

    #[test]
    fn a_ghost_starts_and_ends_without_a_jump_being_heard() {
        let mut overlap = Overlap { enabled: true, ..Overlap::default() };
        overlap.add(cut(vec![0x22; 4], 140));
        let first = overlap.span();
        // The ghost starts at the value the DAC shows (128): nothing to hear.
        assert_eq!(first, GhostSpan { level: 0, change: GhostChange::None });
        let period = DEFAULT_PERIOD;
        overlap.advance(period);
        assert_eq!(overlap.span(), GhostSpan { level: 24, change: GhostChange::Step(period) });
        overlap.advance(period);
        assert_eq!(overlap.span().level, 26);
        // Eight codes: the ghost ends after its eighth decode.
        for _ in 0..6 {
            overlap.advance(period);
        }
        let end = overlap.span();
        assert_eq!(end.level, 0);
        assert!(matches!(end.change, GhostChange::Jump(j) if j < 0), "{end:?}");
        assert!(overlap.idle());
    }

    #[test]
    fn at_most_three_ghosts_and_a_stop_ends_them() {
        let mut overlap = Overlap { enabled: true, ..Overlap::default() };
        for level in [130, 140, 150, 160] {
            let mut cut = cut(vec![0x22; 4], level);
            cut.shown = level;
            overlap.add(cut);
        }
        assert_eq!(overlap.span().level, (12 + 22 + 32) * 2, "the oldest dropped");
        overlap.stop();
        assert_eq!(overlap.span().change, GhostChange::Jump(-((12 + 22 + 32) * 2)));
        // Nothing is kept while the setting is off.
        let mut off = Overlap::default();
        off.add(cut(vec![0x22], 140));
        assert!(off.idle());
    }

    #[test]
    fn the_period_follows_timer_1() {
        // Duke Nukem 3D's player: TM1C=80 (one peripheral cycle per count),
        // TM1D=D0, every third interrupt: 8 kHz.
        let mut fast = cut(vec![0], 128);
        fast.timer_units = Some(3456 * 0xD0);
        let hz = super::super::MASTER_HZ as f64 * f64::from(super::super::SAMPLE_RATE)
            / fast.period() as f64;
        assert!((hz - 8_013.0).abs() < 1.0, "{hz}");
        assert_eq!(cut(vec![0], 128).period(), DEFAULT_PERIOD);
    }
}
