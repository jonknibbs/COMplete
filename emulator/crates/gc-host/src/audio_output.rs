//! Host output stage: turns the emulated speaker signal into playable PCM.
//!
//! This runs after emulation and never feeds back into it: the profile
//! changes only what the host plays or records, never machine state, save
//! states, or the raw mixer PCM (`Audio::drain_samples`).
//!
//! - [`OutputProfile::Accurate`] is the original path: AC coupling
//!   ([`SpeakerFilter`]) and hard clipping at the i16 limits.
//! - [`OutputProfile::Speaker`] adds the console speaker's measured
//!   response: a first-order roll-off from about 2.2 kHz. Recordings of the
//!   boot speech and of Batman and Robin's music on a real console, against
//!   the emulator's output for the same sounds, are flat within 3 dB from
//!   100 Hz to 1.6 kHz and then fall about 6 dB per octave (-6 dB at 4 kHz,
//!   -11 at 8 kHz, -14 at 12.7 kHz). The recordings were made through a
//!   camera microphone, so this is the sound in the room, not a line-out
//!   capture (`docs/cartridge-survey.md`, hardware recordings).
//! - [`OutputProfile::Clean`] keeps the full band but softens the
//!   generator's step edges with a gentle 10 kHz low-pass.
//!
//! Speaker and Clean end in a soft limiter, so loud mixes (all channels at
//! full volume, or direct-DAC streams near full scale) round off instead of
//! clipping hard.
//!
//! The stage works on left and right frames; each side has its own filters.
//! Without stereo rendering (`Audio::is_stereo`) both sides are the same.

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
                "Sounds like the console's own speaker, measured from recordings of a real one."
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

    /// A first-order low-pass (bilinear transform): -3 dB at `hz`, then
    /// 6 dB per octave.
    fn low_pass_first_order(hz: f32) -> Self {
        let k = (PI * hz / SAMPLE_RATE as f32).tan();
        Self::new([k, k, 0.0], [1.0 + k, k - 1.0, 0.0])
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

/// The speaker's measured roll-off (see the module documentation).
const SPEAKER_CORNER_HZ: f32 = 2_200.0;

/// One side's filters.
#[derive(Clone, Default)]
struct Chain {
    coupling: SpeakerFilter,
    filters: Vec<Biquad>,
}

impl Chain {
    fn process(&mut self, sample: i32, limit: bool) -> f32 {
        let mut x = self.coupling.process(sample);
        for f in &mut self.filters {
            x = f.process(x);
        }
        if limit { soft_limit(x) } else { x }
    }
}

#[derive(Clone)]
pub struct OutputStage {
    profile: OutputProfile,
    chains: [Chain; 2],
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
            OutputProfile::Speaker => vec![Biquad::low_pass_first_order(SPEAKER_CORNER_HZ)],
            OutputProfile::Clean => vec![Biquad::low_pass(10_000.0, Q)],
        };
        let chain = Chain { coupling: SpeakerFilter::default(), filters };
        OutputStage { profile, chains: [chain.clone(), chain] }
    }

    pub fn profile(&self) -> OutputProfile {
        self.profile
    }

    /// One speaker frame (`Audio::drain_speaker_frames`) to left and right
    /// PCM in i16 range, before the host volume.
    pub fn process(&mut self, frame: [i32; 2]) -> [f32; 2] {
        let limit = self.profile != OutputProfile::Accurate;
        let [left, right] = &mut self.chains;
        [left.process(frame[0], limit), right.process(frame[1], limit)]
    }

    /// [`Self::process`] as i16, clipped at the limits.
    pub fn process_i16(&mut self, frame: [i32; 2]) -> [i16; 2] {
        self.process(frame).map(|x| x.clamp(-32768.0, 32767.0) as i16)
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
        let out: Vec<f32> = input.map(|s| stage.process([s, s])[0]).collect();
        let tail = &out[out.len() / 2..];
        (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt()
    }

    #[test]
    fn accurate_matches_the_original_speaker_path() {
        let mut stage = OutputStage::new(OutputProfile::Accurate);
        let mut filter = SpeakerFilter::default();
        for s in tone(440.0, 50_000.0, 4800).chain(std::iter::repeat_n(65_279, 100)) {
            let expected = filter.process(s);
            let [left, right] = stage.process([s, s]);
            assert_eq!(left.to_bits(), expected.to_bits());
            assert_eq!(right.to_bits(), expected.to_bits());
            assert_eq!(
                OutputStage::new(OutputProfile::Accurate).process_i16([s, 0])[0],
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
                for y in stage.process([s, -s]) {
                    assert!(y.abs() <= FULL_SCALE, "{profile:?} gave {y}");
                }
            }
        }
        assert_eq!(soft_limit(1000.0), 1000.0);
        assert!(soft_limit(1e9) <= FULL_SCALE);
        assert!(soft_limit(-1e9) >= -FULL_SCALE);
    }

    #[test]
    fn speaker_profile_shapes_the_band() {
        let n = 48_000;
        // The measured response: flat from the AC coupling (about 80 Hz) to
        // about 1.6 kHz, then 6 dB per octave.
        let speaker = |hz| rms(OutputProfile::Speaker, tone(hz, 10_000.0, n));
        let accurate = |hz| rms(OutputProfile::Accurate, tone(hz, 10_000.0, n));
        let db = |hz| 20.0 * (speaker(hz) / accurate(hz)).log10();
        assert!(db(150.0).abs() < 0.5, "{}", db(150.0));
        assert!(db(1_000.0) > -1.5, "{}", db(1_000.0));
        assert!((-7.5..-5.0).contains(&db(4_000.0)), "{}", db(4_000.0));
        assert!((-13.0..-10.0).contains(&db(8_000.0)), "{}", db(8_000.0));
        // Clean passes the mid band almost unchanged.
        let clean = rms(OutputProfile::Clean, tone(1_500.0, 10_000.0, n));
        let plain = rms(OutputProfile::Accurate, tone(1_500.0, 10_000.0, n));
        assert!((clean / plain - 1.0).abs() < 0.05, "{clean} vs {plain}");
    }

    #[test]
    fn sides_are_filtered_apart() {
        let mut stage = OutputStage::new(OutputProfile::Speaker);
        let mut heard = 0.0f32;
        for s in tone(440.0, 10_000.0, 4_800) {
            let [l, r] = stage.process([s, 0]);
            assert!(r.abs() < 1e-3, "{r}");
            heard = heard.max(l.abs());
        }
        assert!(heard > 1_000.0);
    }

    #[test]
    fn profile_ids_round_trip() {
        for p in OutputProfile::ALL {
            assert_eq!(OutputProfile::parse(p.id()), Some(p));
        }
        assert_eq!(OutputProfile::parse("loud"), None);
    }
}
