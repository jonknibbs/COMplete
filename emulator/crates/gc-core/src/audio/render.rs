//! Host-only enhanced rendering of the speaker signal (PLAN item 27).
//!
//! The default speaker signal is the raw mix integrated over each output
//! sample (a box filter), with every generator step and DAC write held as a
//! hard step. When any [`RenderOptions`] is on, a [`Renderer`] builds the
//! speaker signal instead, from the four sources (SG0, SG1, SG2 and the DAC)
//! kept apart:
//!
//! - **Band-limited:** the mix is integrated over quarter samples (192 kHz)
//!   and decimated through a windowed-sinc low-pass (0.25 ms delay). A
//!   13 kHz square wave's third harmonic, which the box filter folds back
//!   to 8.9 kHz at -22 dB, falls below -100 dB.
//! - **Interpolated samples:** a DAC stream is reconstructed with a
//!   Catmull-Rom curve through its written values instead of a staircase
//!   (zero-order hold): an 8 kHz stream's 7 kHz image drops from -22 dB to
//!   -49 dB. The curve reaches each value two writes after it was written,
//!   about 0.25 ms later at 8 kHz.
//! - **Smooth waves** (experimental): SG0/SG1 glide linearly between their
//!   32 wave steps instead of stepping. Some games rely on the stepped
//!   timbre.
//! - **Stereo:** SG0 leans left and SG1 right by the chosen width; the noise
//!   channel and the DAC stay centred. The hardware itself is mono.
//!
//! Ghost voices (cut-off samples finishing, [`super::overlap`]) are a fifth
//! source, centred, drawn like the DAC.
//!
//! The renderer follows the speaker model's decisions ([`Change`]): it
//! absorbs mode switches, ramp steps and sample starts per source, so it
//! clicks no more than the default path. It never touches
//! machine state or the raw mix.

use super::overlap::{GhostChange, GhostSpan};
use super::speaker::{Change, SPEAKER_OFFSET_DECAY};
use super::{MASTER_HZ, SAMPLE_RATE};

/// The host's choice of enhanced rendering. All off is the default speaker
/// signal, bit for bit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderOptions {
    pub band_limited: bool,
    pub interpolate_samples: bool,
    pub smooth_waves: bool,
    /// How far SG0 is panned left and SG1 right, 0 (mono) to 100.
    pub stereo_width: u8,
}

impl RenderOptions {
    /// Whether any option is on, so a [`Renderer`] is needed.
    pub fn any(&self) -> bool {
        *self != Self::default()
    }

    pub fn stereo(&self) -> bool {
        self.stereo_width > 0
    }
}

/// SG0, SG1, SG2, the DAC, then the ghost voices.
const SOURCES: usize = 5;
const DAC: usize = 3;
const GHOST: usize = 4;
/// Sub-samples per output sample when band-limited.
const OVERSAMPLE: u64 = 4;
/// Decimation filter length: odd, so its delay is a whole number of
/// sub-samples, and a multiple of [`OVERSAMPLE`] plus one, so the delay is a
/// whole number of output samples.
const TAPS: usize = 97;
/// Decimation filter cut-off.
const CUTOFF_HZ: f64 = 20_500.0;
/// Bound on each source's offset, in mixer level units (as the speaker's).
const OFFSET_LIMIT: f64 = 4096.0;
/// Mixer level units to output units, as the speaker signal scales them.
const OUTPUT_SCALE: f64 = 32767.0 / 256.0;

/// What the renderer needs to know about the channels for one span.
pub(super) struct Voices {
    /// Each channel's volume, 0 when it is off.
    pub volumes: [i64; 3],
    /// Each channel's current waveform value.
    pub values: [i64; 3],
    /// SG0's and SG1's next wave step value.
    pub next: [i64; 2],
    /// How far SG0 and SG1 are through their current step, and its length,
    /// in phase units (length 0 when off).
    pub phase: [u64; 2],
    pub period: [u64; 2],
    /// Whether the DAC is heard, and its value.
    pub direct: bool,
    pub dac: u8,
}

fn dac_level(dac: u8) -> f64 {
    (f64::from(dac) - 128.0) * 2.0
}

pub(super) struct Renderer {
    options: RenderOptions,
    /// Left and right gain of each source.
    gains: [[f64; SOURCES]; 2],
    /// Absorbed steps per source, decaying back to zero.
    offsets: [f64; SOURCES],
    /// Each source's level at the end of the last span.
    last: [f64; SOURCES],
    curve: DacCurve,
    /// The ghost voices' sum, drawn as the DAC is.
    ghost_curve: DacCurve,
    /// The current sub-sample's integral, per side, and the phase units it
    /// covers. The mixer says where sub-samples end (`end_sub`), so the
    /// renderer stays in step however far into a sample it starts.
    acc: [f64; 2],
    acc_span: u64,
    /// Each tone channel's volume at the last tick, for note edges.
    volumes: [i64; 3],
    decimator: Option<Box<Decimator>>,
    /// The last sub-sample, the output when not band-limited.
    plain: [f64; 2],
}

impl Renderer {
    pub(super) fn new(options: RenderOptions) -> Self {
        let w = f64::from(options.stereo_width.min(100)) / 100.0;
        Renderer {
            options,
            gains: [[1.0, 1.0 - w, 1.0, 1.0, 1.0], [1.0 - w, 1.0, 1.0, 1.0, 1.0]],
            offsets: [0.0; SOURCES],
            last: [0.0; SOURCES],
            curve: DacCurve::default(),
            ghost_curve: DacCurve::default(),
            acc: [0.0; 2],
            acc_span: 0,
            volumes: [0; 3],
            decimator: options.band_limited.then(|| Box::new(Decimator::new())),
            plain: [0.0; 2],
        }
    }

    pub(super) fn options(&self) -> RenderOptions {
        self.options
    }

    /// Sub-samples per output sample; spans must not cross their edges.
    pub(super) fn oversample(&self) -> u64 {
        if self.decimator.is_some() { OVERSAMPLE } else { 1 }
    }

    /// The channels at the start of a tick. With note-edge smoothing (the
    /// speaker model's option), absorbs the step each volume change makes at
    /// the level this renderer plays, as the speaker model does at its own.
    pub(super) fn note_edges(&mut self, voices: &Voices, smooth: bool) {
        if smooth {
            for i in 0..3 {
                let unit = if i < 2 {
                    self.wave_unit(voices, i, voices.phase[i])
                } else {
                    voices.values[2] as f64
                };
                let step = unit * (voices.volumes[i] - self.volumes[i]) as f64;
                self.offsets[i] -= step;
                self.last[i] += step;
            }
        }
        self.volumes = voices.volumes;
    }

    /// Renders `span` phase units of `voices`, after the speaker classified
    /// the DAC's `change` at the span's start. In a sample start's window the
    /// DAC level's changes, at the span's start and across it, are absorbed by
    /// the speaker model's `start_weight`. The ghosts' jumps are absorbed.
    pub(super) fn span(
        &mut self,
        change: Change,
        voices: &Voices,
        span: u64,
        start_weight: f64,
        ghost: GhostSpan,
    ) {
        let level = dac_level(voices.dac);
        match change {
            Change::None => {}
            Change::Content(interval) if self.options.interpolate_samples => {
                self.curve.push(level, interval);
            }
            _ => self.curve.hold(level),
        }
        let ghost_level = ghost.level as f64;
        match ghost.change {
            GhostChange::None => {}
            GhostChange::Step(interval) if self.options.interpolate_samples => {
                self.ghost_curve.push(ghost_level, interval);
            }
            _ => self.ghost_curve.hold(ghost_level),
        }
        let now = self.levels_at_start(voices);
        if let GhostChange::Jump(_) = ghost.change {
            self.absorb(GHOST, self.last[GHOST] - now[GHOST]);
        }
        match change {
            Change::ModeSwitch => (0..=DAC).for_each(|i| self.absorb(i, self.last[i] - now[i])),
            Change::RampStep => self.absorb(DAC, self.last[DAC] - now[DAC]),
            Change::None | Change::SampleStart | Change::Content(_) => {
                self.absorb(DAC, (self.last[DAC] - now[DAC]) * start_weight);
            }
        }
        let average = self.averages(voices, span);
        if start_weight > 0.0 {
            self.absorb(DAC, (now[DAC] - self.last[DAC]) * start_weight);
        }
        for (side, acc) in self.acc.iter_mut().enumerate() {
            let value: f64 = (0..SOURCES)
                .map(|i| self.gains[side][i] * (average[i] + self.offsets[i]))
                .sum();
            *acc += value * span as f64;
        }
        self.acc_span += span;
    }

    /// Ends a sub-sample (an output sample when not band-limited).
    pub(super) fn end_sub(&mut self) {
        let span = self.acc_span.max(1) as f64;
        let value = self.acc.map(|a| a / span);
        match &mut self.decimator {
            Some(decimator) => decimator.push(value),
            None => self.plain = value,
        }
        self.acc = [0.0; 2];
        self.acc_span = 0;
    }

    fn absorb(&mut self, source: usize, step: f64) {
        self.offsets[source] = (self.offsets[source] + step).clamp(-OFFSET_LIMIT, OFFSET_LIMIT);
    }

    /// Each source's level at the start of a span.
    fn levels_at_start(&self, voices: &Voices) -> [f64; SOURCES] {
        std::array::from_fn(|i| match i {
            0 | 1 => self.wave_level(voices, i, voices.phase[i]),
            2 => (voices.values[2] * voices.volumes[2]) as f64,
            DAC if voices.direct => self.curve.value(),
            DAC => 0.0,
            _ => self.ghost_curve.value(),
        })
    }

    /// SG0's or SG1's level `phase` units into its current step.
    fn wave_level(&self, voices: &Voices, i: usize, phase: u64) -> f64 {
        self.wave_unit(voices, i, phase) * voices.volumes[i] as f64
    }

    /// SG0's or SG1's waveform value `phase` units into its current step,
    /// before the volume.
    fn wave_unit(&self, voices: &Voices, i: usize, phase: u64) -> f64 {
        let value = voices.values[i] as f64;
        if self.options.smooth_waves && voices.period[i] != 0 {
            let t = phase as f64 / voices.period[i] as f64;
            value + (voices.next[i] as f64 - value) * t
        } else {
            value
        }
    }

    /// Each source's average level over the span; records the levels at its
    /// end in `last`.
    fn averages(&mut self, voices: &Voices, span: u64) -> [f64; SOURCES] {
        let mut average = [0.0; SOURCES];
        for i in 0..2 {
            let start = self.wave_level(voices, i, voices.phase[i]);
            let end = self.wave_level(voices, i, voices.phase[i] + span);
            average[i] = (start + end) / 2.0;
            self.last[i] = end;
        }
        average[2] = (voices.values[2] * voices.volumes[2]) as f64;
        self.last[2] = average[2];
        let dac = self.curve.integrate(span);
        (average[DAC], self.last[DAC]) = if voices.direct {
            (dac, self.curve.value())
        } else {
            (0.0, 0.0)
        };
        average[GHOST] = self.ghost_curve.integrate(span);
        self.last[GHOST] = self.ghost_curve.value();
        average
    }

    /// Ends an output sample: returns the left and right speaker values.
    pub(super) fn finish_sample(&mut self) -> [i32; 2] {
        let value = match &self.decimator {
            Some(decimator) => decimator.output(!self.options.stereo()),
            None => self.plain,
        };
        for offset in &mut self.offsets {
            *offset -= *offset / SPEAKER_OFFSET_DECAY as f64;
        }
        value.map(|v| (v * OUTPUT_SCALE).round() as i32)
    }
}

/// A Catmull-Rom curve through the DAC's written values. It draws the
/// segment between the second and third of the last four points, over the
/// interval between the last two writes. If no write comes for twice that
/// interval the stream has stopped, and the curve moves on to the last value.
#[derive(Clone, Copy, Debug)]
struct DacCurve {
    points: [f64; 4],
    /// Segment length and how far into it, in phase units.
    period: u64,
    elapsed: u64,
}

impl Default for DacCurve {
    fn default() -> Self {
        DacCurve { points: [0.0; 4], period: MASTER_HZ, elapsed: 0 }
    }
}

impl DacCurve {
    /// Shortest and longest segment: one output sample, and the idle time
    /// after which the speaker model treats a write as a sample start.
    const MIN_PERIOD: u64 = MASTER_HZ;
    const MAX_PERIOD: u64 = super::speaker::SAMPLE_IDLE_SPAN;

    fn hold(&mut self, value: f64) {
        *self = DacCurve { points: [value; 4], ..DacCurve::default() };
    }

    fn push(&mut self, value: f64, interval: u64) {
        let [_, a, b, c] = self.points;
        self.points = [a, b, c, value];
        self.period = interval.clamp(Self::MIN_PERIOD, Self::MAX_PERIOD);
        self.elapsed = 0;
    }

    fn settled(&self) -> bool {
        self.points[1..].iter().all(|&p| p == self.points[3])
    }

    /// The curve at `u` (0 to 1) through the current segment, integrated
    /// from 0: `a u + b u^2/2 + c u^3/3 + d u^4/4`.
    fn integral(&self, u: f64) -> f64 {
        let [p0, p1, p2, p3] = self.points;
        let b = 0.5 * (p2 - p0);
        let c = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
        let d = 0.5 * (-p0 + 3.0 * p1 - 3.0 * p2 + p3);
        u * (p1 + u * (b / 2.0 + u * (c / 3.0 + u * d / 4.0)))
    }

    fn value(&self) -> f64 {
        if self.elapsed >= self.period {
            return self.points[2];
        }
        let [p0, p1, p2, p3] = self.points;
        let u = self.elapsed as f64 / self.period as f64;
        let b = 0.5 * (p2 - p0);
        let c = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
        let d = 0.5 * (-p0 + 3.0 * p1 - 3.0 * p2 + p3);
        p1 + u * (b + u * (c + u * d))
    }

    /// The average over the next `span` phase units, moving the curve on.
    fn integrate(&mut self, span: u64) -> f64 {
        let mut total = 0.0;
        let mut left = span;
        while left > 0 {
            let chunk;
            if self.elapsed < self.period {
                chunk = left.min(self.period - self.elapsed);
                let p = self.period as f64;
                let (u0, u1) = (self.elapsed as f64 / p, (self.elapsed + chunk) as f64 / p);
                total += (self.integral(u1) - self.integral(u0)) * p;
            } else if !self.settled() {
                chunk = left.min(2 * self.period - self.elapsed);
                total += self.points[2] * chunk as f64;
            } else {
                chunk = left;
                total += self.points[2] * chunk as f64;
            }
            self.elapsed += chunk;
            left -= chunk;
            if !self.settled() && self.elapsed >= 2 * self.period {
                let [_, a, b, c] = self.points;
                self.points = [a, b, c, c];
                self.elapsed = 0;
            }
        }
        total / span as f64
    }
}

/// Blackman-windowed sinc low-pass on the sub-sample stream, evaluated once
/// per output sample.
struct Decimator {
    taps: [f64; TAPS],
    history: [[f64; TAPS]; 2],
    /// Where the next sub-sample goes.
    pos: usize,
}

impl Decimator {
    fn new() -> Self {
        let rate = f64::from(SAMPLE_RATE) * OVERSAMPLE as f64;
        let fc = CUTOFF_HZ / rate;
        let middle = (TAPS - 1) as f64 / 2.0;
        let mut taps: [f64; TAPS] = std::array::from_fn(|n| {
            let x = n as f64 - middle;
            let sinc = if x == 0.0 {
                2.0 * fc
            } else {
                (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x)
            };
            let phase = 2.0 * std::f64::consts::PI * n as f64 / (TAPS - 1) as f64;
            sinc * (0.42 - 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos())
        });
        let sum: f64 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= sum);
        Decimator { taps, history: [[0.0; TAPS]; 2], pos: 0 }
    }

    fn push(&mut self, value: [f64; 2]) {
        for (history, v) in self.history.iter_mut().zip(value) {
            history[self.pos] = v;
        }
        self.pos = (self.pos + 1) % TAPS;
    }

    /// The left and right output samples; `mono` when both sides were pushed
    /// the same values, so one sum serves both.
    fn output(&self, mono: bool) -> [f64; 2] {
        let side = |history: &[f64; TAPS]| {
            // The kernel is symmetric, so its order against time is free.
            let (older, newer) = history.split_at(self.pos);
            let (first, second) = self.taps.split_at(newer.len());
            dot(newer, first) + dot(older, second)
        };
        let left = side(&self.history[0]);
        [left, if mono { left } else { side(&self.history[1]) }]
    }
}

/// Sums products in four lanes, which the compiler can vectorise.
fn dot(a: &[f64], b: &[f64]) -> f64 {
    let (a4, a_rest) = a.as_chunks::<4>();
    let (b4, b_rest) = b.as_chunks::<4>();
    let mut lanes = [0.0; 4];
    for (x, y) in a4.iter().zip(b4) {
        for (lane, (x, y)) in lanes.iter_mut().zip(x.iter().zip(y)) {
            *lane += x * y;
        }
    }
    lanes.iter().sum::<f64>() + a_rest.iter().zip(b_rest).map(|(x, y)| x * y).sum::<f64>()
}

#[cfg(test)]
mod tests;
