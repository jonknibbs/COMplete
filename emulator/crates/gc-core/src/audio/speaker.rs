//! The host-only speaker model and AC coupling (not part of save states).

use super::{MASTER_HZ, SAMPLE_RATE};

/// SGDA changes of one code this soon after the previous change are anti-pop
/// ramp steps. Measured ramps step every 24-255 CPU cycles; sample streams
/// write no faster than every 626 cycles.
pub(super) const RAMP_STEP_SPAN: u64 = 256 * 2 * SAMPLE_RATE as u64;
/// A DAC that has held one value this long (8192 CPU cycles, ~1.5 ms, about
/// 12 periods of an 8 kHz stream) has stopped playing; its next change starts
/// a sample.
pub(super) const SAMPLE_IDLE_SPAN: u64 = 8192 * 2 * SAMPLE_RATE as u64;
/// Phase units (4 ms) after a sample start during which the DAC's changes
/// are absorbed: wholly for the first half, then less and less.
pub(super) const START_SPAN: u64 = 4 * SAMPLE_RATE as u64 / 1000 * MASTER_HZ;
/// Output samples for the speaker offset to decay by a factor of e (~85 ms).
pub(super) const SPEAKER_OFFSET_DECAY: i64 = 4096;
const SPEAKER_FRACTION_BITS: u32 = 16;
/// Bound on the speaker offset, in mixer level units with fraction bits:
/// several times the largest real step (three tones at full volume, about
/// 744), so a cart writing the sound registers every instruction cannot
/// overflow the per-sample integral.
const SPEAKER_OFFSET_LIMIT: i64 = 4096 << SPEAKER_FRACTION_BITS;


/// What the DAC did at a span boundary, as the speaker model classified it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    None,
    /// The DAC took over from the tone channels or gave way to them.
    ModeSwitch,
    /// One step of an anti-pop ramp.
    RampStep,
    /// The first value of a sample, after the DAC was idle.
    SampleStart,
    /// The next value of a playing sample, this many phase units after the
    /// previous one.
    Content(u64),
}

/// Host-only playback model, not part of save states. The speaker signal is
/// the raw mix plus an offset that absorbs direct-DAC mode switches and
/// fast SGDA ramps, then relaxes slowly back to zero. This removes the clicks
/// those transitions would otherwise produce without altering sample content.
///
/// Optionally (off by default) it also absorbs the steps a game makes by
/// changing a tone channel's volume or switching it on or off. Some music
/// drivers cut each note to silence and restart it at full volume in one
/// write (Duke Nukem 3D's does, between every note); with the waveform away
/// from zero at that instant the output jumps, which clicks on hardware too.
/// The jump goes into the same decaying offset as a mode switch, so the
/// note's new volume applies at once but without the click.
///
/// Optionally (on by default) it also absorbs sample starts. Many samples
/// begin far from the DAC's resting centre and stay there (the boot jingle's
/// and boot speech's first bytes go 128 -> 213 -> 255), which pops on
/// hardware too. The DAC's changes over a sample's first milliseconds go into
/// the decaying offset, so the sample's level is reached over ~85 ms rather
/// than at once: slow enough for the AC coupling to take out without a thump.
/// Fading the start in over a few milliseconds is not enough, because the AC
/// coupling's own time constant is about 2 ms.
pub(super) struct Speaker {
    /// Offset from the raw level, in mixer level units with fraction bits.
    offset: i64,
    /// Offset integrated over the current partial sample.
    bias: i64,
    direct: bool,
    level: i64,
    dac: u8,
    since_dac_change: u64,
    pub(super) smooth_starts: bool,
    pub(super) smooth_notes: bool,
    /// Each tone channel's effective volume (0 when off) in the last span.
    tone_volumes: [i64; 3],
    /// The last DAC event was a mode switch or ramp step, so the next content
    /// change starts a sample even if it comes quickly.
    armed: bool,
    /// Phase units left of the current sample start's window.
    pub(super) start_left: u64,
}

impl Default for Speaker {
    fn default() -> Self {
        Self {
            offset: 0,
            bias: 0,
            direct: false,
            level: 0,
            dac: 0,
            since_dac_change: 0,
            smooth_starts: true,
            smooth_notes: false,
            tone_volumes: [0; 3],
            armed: false,
            start_left: 0,
        }
    }
}

impl Speaker {
    pub(super) fn new(direct: bool, dac: u8, smooth_starts: bool, smooth_notes: bool) -> Self {
        Self {
            direct,
            level: if direct {
                (i64::from(dac) - 128) * 2
            } else {
                0
            },
            dac,
            since_dac_change: SAMPLE_IDLE_SPAN,
            smooth_starts,
            smooth_notes,
            ..Self::default()
        }
    }

    /// Moves to the level of the next span, and says what the DAC did.
    pub(super) fn update(&mut self, direct: bool, dac: u8, level: i64) -> Change {
        let mut change = Change::None;
        if direct != self.direct {
            self.absorb(self.level - level);
            self.direct = direct;
            self.since_dac_change = 0;
            self.armed = true;
            self.start_left = 0;
            change = Change::ModeSwitch;
        } else if direct && dac != self.dac {
            let delta = i64::from(dac) - i64::from(self.dac);
            let ramp_step = delta.abs() == 1 && self.since_dac_change < RAMP_STEP_SPAN;
            change = if ramp_step {
                self.absorb(-delta * 2);
                Change::RampStep
            } else if self.armed || self.since_dac_change >= SAMPLE_IDLE_SPAN {
                if self.smooth_starts {
                    self.start_left = START_SPAN;
                }
                Change::SampleStart
            } else {
                Change::Content(self.since_dac_change)
            };
            if !ramp_step && self.start_left > 0 {
                let step = i128::from(-delta * 2) << SPEAKER_FRACTION_BITS;
                let weight = start_weight(self.start_left);
                self.absorb_fraction((step * i128::from(weight) / i128::from(START_SPAN)) as i64);
            }
            self.armed = ramp_step;
            self.since_dac_change = 0;
        }
        self.dac = dac;
        self.level = level;
        change
    }

    /// Hides a level step of `step` (mixer units) in the decaying offset.
    pub(super) fn absorb(&mut self, step: i64) {
        self.absorb_fraction(step << SPEAKER_FRACTION_BITS);
    }

    /// [`Self::absorb`] for a step that already has the fraction bits.
    fn absorb_fraction(&mut self, step: i64) {
        self.offset = (self.offset + step).clamp(-SPEAKER_OFFSET_LIMIT, SPEAKER_OFFSET_LIMIT);
    }

    /// How much of a DAC change in the coming span is absorbed, 0 to 1: the
    /// renderer absorbs its own DAC level's changes by the same weight.
    pub(super) fn start_weight(&self) -> f64 {
        start_weight(self.start_left) as f64 / START_SPAN as f64
    }

    /// Tone channel volumes (0 for a channel that is off) and waveform
    /// values at the start of a tick. With note-edge smoothing, the step the
    /// volume changes since the last span make is absorbed into the offset.
    pub(super) fn note_edges(&mut self, volumes: [i64; 3], values: [i64; 3]) {
        if self.smooth_notes {
            let step: i64 = (0..3)
                .map(|i| values[i] * (volumes[i] - self.tone_volumes[i]))
                .sum();
            self.absorb(-step);
            // A DAC mode switch in this tick then absorbs only the rest.
            self.level += step;
        }
        self.tone_volumes = volumes;
    }

    pub(super) fn advance(&mut self, span: u64) {
        self.bias += self.offset * span as i64;
        self.since_dac_change = self.since_dac_change.saturating_add(span);
        self.start_left = self.start_left.saturating_sub(span);
    }

    pub(super) fn finish_sample(&mut self, integral: i64) -> i32 {
        let scaled = (i128::from(integral) << SPEAKER_FRACTION_BITS) + i128::from(self.bias);
        let sample = scaled * 32767 / ((256 * MASTER_HZ as i128) << SPEAKER_FRACTION_BITS);
        self.bias = 0;
        self.offset -= self.offset / SPEAKER_OFFSET_DECAY;
        sample as i32
    }
}

/// The absorbed share of a DAC change with `left` phase units of a sample
/// start's window to go, in units of [`START_SPAN`].
fn start_weight(left: u64) -> u64 {
    left.saturating_mul(2).min(START_SPAN)
}

/// The host's AC coupling: a one-pole high-pass (about 80 Hz) that turns the
/// speaker signal into playable PCM, removing the DC level of direct-DAC
/// playback.
#[derive(Clone, Default)]
pub struct SpeakerFilter {
    previous_input: f32,
    previous_output: f32,
}

impl SpeakerFilter {
    const COEFFICIENT: f32 = 0.989_583;

    pub fn process(&mut self, sample: i32) -> f32 {
        let input = sample as f32;
        let output = Self::COEFFICIENT * (self.previous_output + (input - self.previous_input));
        self.previous_input = input;
        self.previous_output = output;
        output
    }
}
