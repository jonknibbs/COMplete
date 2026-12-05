//! Host output stage: turns the emulated speaker signal into playable PCM.
//!
//! This runs after emulation and never feeds back into it: the profile
//! changes only what the host plays or records, never machine state, save
//! states, or the raw mixer PCM (`Audio::drain_samples`).
//!
//! - [`OutputProfile::Accurate`] is the original path: AC coupling
//!   ([`SpeakerFilter`]) and hard clipping at the i16 limits.
//! - [`OutputProfile::Speaker`] adds an approximation of the console's small
//!   speaker: little below about 400 Hz and a roll-off above about 5 kHz.
//!   Its corner frequencies are not yet calibrated against hardware
//!   recordings.
//! - [`OutputProfile::Clean`] keeps the full band but softens the
//!   generator's step edges with a gentle 10 kHz low-pass.
//!
//! Speaker and Clean end in a soft limiter, so loud mixes (all channels at
//! full volume, or direct-DAC streams near full scale) round off instead of
//! clipping hard.

use std::f32::consts::PI;

use gc_core::audio::{SAMPLE_RATE, SpeakerFilter};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OutputProfile {
    #[default]
    Accurate,
    Speaker,
    Clean,
}

impl OutputProfile {
    pub const ALL: [OutputProfile; 3] =
        [OutputProfile::Accurate, OutputProfile::Speaker, OutputProfile::Clean];

    /// Settings and command-line name.
    pub fn id(self) -> &'static str {
        match self {
            OutputProfile::Accurate => "accurate",
            OutputProfile::Speaker => "speaker",
            OutputProfile::Clean => "clean",
        }
    }

    pub fn parse(s: &str) -> Option<OutputProfile> {
        Self::ALL.into_iter().find(|p| p.id().eq_ignore_ascii_case(s))
    }

    pub fn label(self) -> &'static str {
        match self {
            OutputProfile::Accurate => "Accurate",
            OutputProfile::Speaker => "Speaker",
            OutputProfile::Clean => "Clean",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            OutputProfile::Accurate => "The raw generator output with only DC removed; loud mixes clip.",
            OutputProfile::Speaker => {
                "Approximates the console's small speaker (thin and tinny). Uncalibrated."
            }
            OutputProfile::Clean => "Softens harsh step edges and rounds off loud peaks.",
        }
    }
}

/// A biquad section (RBJ audio-EQ cookbook), transposed direct form II.
#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn new(b: [f32; 3], a: [f32; 3]) -> Self {
        Biquad {
            b0: b[0] / a[0],
            b1: b[1] / a[0],
            b2: b[2] / a[0],
            a1: a[1] / a[0],
            a2: a[2] / a[0],
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn w0(hz: f32) -> (f32, f32) {
        let w0 = 2.0 * PI * hz / SAMPLE_RATE as f32;
        (w0.cos(), w0.sin())
    }

    fn low_pass(hz: f32, q: f32) -> Self {
        let (cos, sin) = Self::w0(hz);
        let alpha = sin / (2.0 * q);
        let b1 = 1.0 - cos;
        Self::new([b1 / 2.0, b1, b1 / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    fn high_pass(hz: f32, q: f32) -> Self {
        let (cos, sin) = Self::w0(hz);
        let alpha = sin / (2.0 * q);
        let b1 = 1.0 + cos;
        Self::new([b1 / 2.0, -b1, b1 / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Butterworth Q for a single second-order section.
const Q: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// Where the soft limiter starts to compress, as a fraction of full scale.
const KNEE: f32 = 0.75;
const FULL_SCALE: f32 = 32767.0;

/// Compresses peaks above [`KNEE`] smoothly towards full scale; never exceeds it.
fn soft_limit(x: f32) -> f32 {
    let knee = KNEE * FULL_SCALE;
    let mag = x.abs();
    if mag <= knee {
        return x;
    }
    let room = FULL_SCALE - knee;
    let over = (mag - knee) / room;
    (knee + room * over.tanh()).copysign(x)
}

#[derive(Clone)]
pub struct OutputStage {
    profile: OutputProfile,
    coupling: SpeakerFilter,
    filters: Vec<Biquad>,
}

impl Default for OutputStage {
    fn default() -> Self {
        Self::new(OutputProfile::Accurate)
    }
}

impl OutputStage {
    pub fn new(profile: OutputProfile) -> Self {
        let filters = match profile {
            OutputProfile::Accurate => Vec::new(),
            OutputProfile::Speaker => vec![
                Biquad::high_pass(400.0, Q),
                Biquad::low_pass(5_000.0, Q),
                Biquad::low_pass(5_000.0, Q),
            ],
            OutputProfile::Clean => vec![Biquad::low_pass(10_000.0, Q)],
        };
        OutputStage { profile, coupling: SpeakerFilter::default(), filters }
    }

    pub fn profile(&self) -> OutputProfile {
        self.profile
    }

    /// One speaker sample (`Audio::drain_speaker_samples`) to PCM in i16
    /// range, before the host volume.
    pub fn process(&mut self, sample: i32) -> f32 {
        let mut x = self.coupling.process(sample);
        if self.profile == OutputProfile::Accurate {
            return x;
        }
        for f in &mut self.filters {
            x = f.process(x);
        }
        soft_limit(x)
    }

    /// [`Self::process`] as i16, clipped at the limits.
    pub fn process_i16(&mut self, sample: i32) -> i16 {
        self.process(sample).clamp(-32768.0, 32767.0) as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, amplitude: f32, n: usize) -> impl Iterator<Item = i32> {
        (0..n).map(move |i| {
            (amplitude * (2.0 * PI * hz * i as f32 / SAMPLE_RATE as f32).sin()) as i32
        })
    }

    /// RMS of the second half of the output (filters settled).
    fn rms(profile: OutputProfile, input: impl Iterator<Item = i32>) -> f32 {
        let mut stage = OutputStage::new(profile);
        let out: Vec<f32> = input.map(|s| stage.process(s)).collect();
        let tail = &out[out.len() / 2..];
        (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt()
    }

    #[test]
    fn accurate_matches_the_original_speaker_path() {
        let mut stage = OutputStage::new(OutputProfile::Accurate);
        let mut filter = SpeakerFilter::default();
        for s in tone(440.0, 50_000.0, 4800).chain(std::iter::repeat_n(65_279, 100)) {
            let expected = filter.process(s);
            assert_eq!(stage.process(s).to_bits(), expected.to_bits());
            assert_eq!(
                OutputStage::new(OutputProfile::Accurate).process_i16(s),
                SpeakerFilter::default().process(s).clamp(-32768.0, 32767.0) as i16
            );
        }
    }

    #[test]
    fn enhanced_profiles_never_clip() {
        // Square wave far beyond full scale: every channel at maximum.
        let square = (0..48_000).map(|i| if i / 40 % 2 == 0 { 120_000 } else { -120_000 });
        for profile in [OutputProfile::Speaker, OutputProfile::Clean] {
            let mut stage = OutputStage::new(profile);
            for s in square.clone() {
                let y = stage.process(s);
                assert!(y.abs() <= FULL_SCALE, "{profile:?} gave {y}");
            }
        }
        assert_eq!(soft_limit(1000.0), 1000.0);
        assert!(soft_limit(1e9) <= FULL_SCALE);
        assert!(soft_limit(-1e9) >= -FULL_SCALE);
    }

    #[test]
    fn speaker_profile_shapes_the_band() {
        let n = 48_000;
        let mid = rms(OutputProfile::Speaker, tone(1_500.0, 10_000.0, n));
        let low = rms(OutputProfile::Speaker, tone(100.0, 10_000.0, n));
        let high = rms(OutputProfile::Speaker, tone(15_000.0, 10_000.0, n));
        assert!(low < mid / 8.0, "low {low} mid {mid}");
        assert!(high < mid / 8.0, "high {high} mid {mid}");
        // Clean passes the mid band almost unchanged.
        let clean = rms(OutputProfile::Clean, tone(1_500.0, 10_000.0, n));
        let accurate = rms(OutputProfile::Accurate, tone(1_500.0, 10_000.0, n));
        assert!((clean / accurate - 1.0).abs() < 0.05, "{clean} vs {accurate}");
    }

    #[test]
    fn profile_ids_round_trip() {
        for p in OutputProfile::ALL {
            assert_eq!(OutputProfile::parse(p.id()), Some(p));
        }
        assert_eq!(OutputProfile::parse("loud"), None);
    }
}
