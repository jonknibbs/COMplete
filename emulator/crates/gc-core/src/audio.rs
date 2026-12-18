//! SM8521 sound generation. Signed wave data follow Sharp's manual, pp. 41-44;
//! tone step timing is fitted to hardware recordings. SG2's undocumented
//! feedback circuit uses an experimental 15-bit
//! maximal-length LFSR; it is not a verified hardware noise sequence.

use std::collections::VecDeque;

use crate::regs;
use crate::system::CPU_HZ;

pub const SAMPLE_RATE: u32 = 48_000;
pub(crate) const MASTER_HZ: u64 = CPU_HZ * 2;
/// Phase units per CPU cycle; one output sample is `MASTER_HZ` units.
const CPU_CYCLE_PHASE: u64 = 2 * SAMPLE_RATE as u64;
/// Phase units per tone or noise step, which lasts n-1 cycles of the
/// peripheral clock (see `bus::PERIPHERAL_HZ`). The manual's n-1 crystal
/// ticks play Batman and Robin's music more than an octave above hardware;
/// with this clock its note constants land on A440 equal temperament.
/// Rounding to whole units is off by under 3 ppm.
const fn step_phase(n: u16) -> u64 {
    let units = n.saturating_sub(1) as u64 * CPU_CYCLE_PHASE * CPU_HZ;
    (units + crate::bus::PERIPHERAL_HZ / 2) / crate::bus::PERIPHERAL_HZ
}
pub(crate) const MAX_PHASE: u64 = step_phase(4095);
const QUEUE_LIMIT: usize = SAMPLE_RATE as usize / 10;
/// SGDA changes of one code this soon after the previous change are anti-pop
/// ramp steps. Measured ramps step every 24-255 CPU cycles; sample streams
/// write no faster than every 626 cycles.
const RAMP_STEP_SPAN: u64 = 256 * 2 * SAMPLE_RATE as u64;
/// A DAC that has held one value this long (8192 CPU cycles, ~1.5 ms, about
/// 12 periods of an 8 kHz stream) has stopped playing; its next change starts
/// a sample.
const SAMPLE_IDLE_SPAN: u64 = 8192 * 2 * SAMPLE_RATE as u64;
/// Output samples over which a sample start fades in (3 ms).
const START_FADE_SAMPLES: u32 = SAMPLE_RATE * 3 / 1000;
/// Output samples for the speaker offset to decay by a factor of e (~85 ms).
const SPEAKER_OFFSET_DECAY: i64 = 4096;
const SPEAKER_FRACTION_BITS: u32 = 16;
/// Bound on the speaker offset, in mixer level units with fraction bits:
/// several times the largest real step (three tones at full volume, about
/// 744), so a cart writing the sound registers every instruction cannot
/// overflow the per-sample integral.
const SPEAKER_OFFSET_LIMIT: i64 = 4096 << SPEAKER_FRACTION_BITS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AudioState {
    pub phase: [u64; 3],
    pub position: [u8; 2],
    pub noise: u16,
    pub sample_phase: u64,
    pub integral: i64,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            phase: [0; 3],
            position: [0; 2],
            noise: 0x7fff,
            sample_phase: 0,
            integral: 0,
        }
    }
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
/// Optionally (on by default) it also fades in sample starts. Many samples
/// begin far from the DAC's resting centre (the boot jingle's first bytes go
/// 128 -> 213 -> 255), which pops on hardware too; the fade eases the speaker
/// from its previous level to the sample over a few milliseconds.
struct Speaker {
    /// Offset from the raw level, in mixer level units with fraction bits.
    offset: i64,
    /// Offset integrated over the current partial sample.
    bias: i64,
    direct: bool,
    level: i64,
    dac: u8,
    since_dac_change: u64,
    smooth_starts: bool,
    smooth_notes: bool,
    /// Each tone channel's effective volume (0 when off) in the last span.
    tone_volumes: [i64; 3],
    /// The last DAC event was a mode switch or ramp step, so the next content
    /// change starts a sample even if it comes quickly.
    armed: bool,
    /// A sample started during the current output sample.
    start_pending: bool,
    fade_left: u32,
    fade_from: i32,
    last_output: i32,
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
            start_pending: false,
            fade_left: 0,
            fade_from: 0,
            last_output: 0,
        }
    }
}

impl Speaker {
    fn new(direct: bool, dac: u8, smooth_starts: bool, smooth_notes: bool) -> Self {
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

    fn update(&mut self, direct: bool, dac: u8, level: i64) {
        if direct != self.direct {
            self.absorb(self.level - level);
            self.direct = direct;
            self.since_dac_change = 0;
            self.armed = true;
        } else if direct && dac != self.dac {
            let delta = i64::from(dac) - i64::from(self.dac);
            let ramp_step = delta.abs() == 1 && self.since_dac_change < RAMP_STEP_SPAN;
            if ramp_step {
                self.absorb(-delta * 2);
            } else if self.armed || self.since_dac_change >= SAMPLE_IDLE_SPAN {
                self.start_pending = true;
            }
            self.armed = ramp_step;
            self.since_dac_change = 0;
        }
        self.dac = dac;
        self.level = level;
    }

    /// Hides a level step of `step` (mixer units) in the decaying offset.
    fn absorb(&mut self, step: i64) {
        self.offset = (self.offset + (step << SPEAKER_FRACTION_BITS))
            .clamp(-SPEAKER_OFFSET_LIMIT, SPEAKER_OFFSET_LIMIT);
    }

    /// Tone channel volumes (0 for a channel that is off) and waveform
    /// values at the start of a tick. With note-edge smoothing, the step the
    /// volume changes since the last span make is absorbed into the offset.
    fn note_edges(&mut self, volumes: [i64; 3], values: [i64; 3]) {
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

    fn advance(&mut self, span: u64) {
        self.bias += self.offset * span as i64;
        self.since_dac_change = self.since_dac_change.saturating_add(span);
    }

    fn finish_sample(&mut self, integral: i64) -> i32 {
        let scaled = (i128::from(integral) << SPEAKER_FRACTION_BITS) + i128::from(self.bias);
        let sample = scaled * 32767 / ((256 * MASTER_HZ as i128) << SPEAKER_FRACTION_BITS);
        self.bias = 0;
        self.offset -= self.offset / SPEAKER_OFFSET_DECAY;
        let mut sample = sample as i32;
        if std::mem::take(&mut self.start_pending) && self.smooth_starts {
            self.fade_from = self.last_output;
            self.fade_left = START_FADE_SAMPLES;
        }
        if self.fade_left > 0 {
            let done = i64::from(START_FADE_SAMPLES - self.fade_left + 1);
            let from = i64::from(self.fade_from);
            sample =
                (from + (i64::from(sample) - from) * done / i64::from(START_FADE_SAMPLES)) as i32;
            self.fade_left -= 1;
        }
        self.last_output = sample;
        sample
    }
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

#[derive(Default)]
pub struct Audio {
    pub(crate) state: AudioState,
    capture: bool,
    samples: VecDeque<(i16, i32)>,
    dropped: u64,
    speaker: Speaker,
    /// Hear the DAC alongside enabled tone channels: the host setting
    /// (see [`Self::set_mix_dac_with_tones`]).
    mix_dac_setting: bool,
    /// The same, asked for by an active enhancement.
    mix_dac_requested: bool,
}

impl Audio {
    /// Capture output at 48 kHz, mono signed PCM. Synthesis always advances even
    /// without capture, so enabling playback never changes machine behavior.
    pub fn set_capture(&mut self, enabled: bool) {
        self.capture = enabled;
        self.clear_samples();
    }

    pub fn drain_samples(&mut self) -> impl Iterator<Item = i16> + '_ {
        self.samples.drain(..).map(|(raw, _)| raw)
    }

    /// Drain the speaker signal, before host-side AC coupling. Direct-DAC
    /// mode switches and anti-pop ramps are absorbed into a slowly decaying
    /// offset, so values can briefly exceed i16.
    pub fn drain_speaker_samples(&mut self) -> impl Iterator<Item = i32> + '_ {
        self.samples.drain(..).map(|(_, speaker)| speaker)
    }

    pub fn clear_samples(&mut self) {
        self.samples.clear();
        self.dropped = 0;
    }

    /// Fade in direct-DAC sample starts in the speaker signal (default on).
    /// Raw PCM and machine state are unaffected.
    pub fn set_smooth_sample_starts(&mut self, enabled: bool) {
        self.speaker.smooth_starts = enabled;
        if !enabled {
            self.speaker.fade_left = 0;
        }
    }

    pub fn smooth_sample_starts(&self) -> bool {
        self.speaker.smooth_starts
    }

    /// Absorb the clicks of tone volume changes in the speaker signal
    /// (default off; see [`Speaker`]). Raw PCM and machine state are
    /// unaffected.
    pub fn set_smooth_note_edges(&mut self, enabled: bool) {
        self.speaker.smooth_notes = enabled;
    }

    pub fn smooth_note_edges(&self) -> bool {
        self.speaker.smooth_notes
    }

    /// Whether the DAC is heard whenever SGC bits 7 and 3 are set, mixed
    /// with the enabled tone channels: the host setting or an active
    /// enhancement asks for it. Otherwise any tone channel bit silences the
    /// DAC (`SGC & 0x8f == 0x88`). Sharp's manual says only that the DAC
    /// drives the output directly when every generator is off; whether real
    /// hardware mutes or mixes it otherwise is unverified. Williams Arcade
    /// Classics' Defender streams its sound effects with SG0 on at volume 0,
    /// which only mixing makes audible.
    pub fn mixes_dac_with_tones(&self) -> bool {
        self.mix_dac_setting || self.mix_dac_requested
    }

    /// The host setting for [`Self::mixes_dac_with_tones`] (default off).
    /// It survives resets and state loads.
    pub fn set_mix_dac_with_tones(&mut self, enabled: bool) {
        self.mix_dac_setting = enabled;
    }

    pub fn mix_dac_setting(&self) -> bool {
        self.mix_dac_setting
    }

    pub(crate) fn set_mix_dac_requested(&mut self, requested: bool) {
        self.mix_dac_requested = requested;
    }

    /// Whether SGC `control` makes the DAC heard.
    fn dac_on(&self, control: u8) -> bool {
        if self.mixes_dac_with_tones() {
            control & 0x88 == 0x88
        } else {
            control & 0x8f == 0x88
        }
    }

    /// Samples lost because a consumer did not drain the bounded output queue.
    pub fn take_dropped_samples(&mut self) -> u64 {
        std::mem::take(&mut self.dropped)
    }

    pub(crate) fn reset(&mut self) {
        self.state = AudioState::default();
        self.speaker = Speaker::new(false, 0, self.speaker.smooth_starts, self.speaker.smooth_notes);
        self.clear_samples();
    }

    pub(crate) fn restore(&mut self, state: AudioState, control: u8, dac: u8) {
        // Version 2 states do not store the host-only speaker offset; assume
        // a settled speaker in the restored mode.
        let (starts, notes) = (self.speaker.smooth_starts, self.speaker.smooth_notes);
        self.speaker = Speaker::new(self.dac_on(control), dac, starts, notes);
        self.state = state;
        self.clear_samples();
    }

    /// Channel `i`'s current waveform value: a signed wave RAM nibble for
    /// SG0/SG1, the noise bit as 7 or -8 for SG2.
    fn channel_value(&self, i: usize, ram: &[u8; crate::bus::RAM_SIZE]) -> i64 {
        if i < 2 {
            let pos = self.state.position[i];
            let base = [regs::SG0W0, regs::SG1W0][i] as usize;
            let nibble = (ram[base + pos as usize / 2] >> ((pos & 1) * 4)) & 15;
            if nibble & 8 != 0 {
                nibble as i64 - 16
            } else {
                nibble as i64
            }
        } else if self.state.noise & 1 != 0 {
            7
        } else {
            -8
        }
    }

    pub(crate) fn tick(&mut self, cycles: u32, ram: &[u8; crate::bus::RAM_SIZE]) {
        let control = ram[regs::SGC as usize];
        let periods: [u64; 3] = std::array::from_fn(|i| {
            let high = [regs::SG0TH, regs::SG1TH, regs::SG2TH][i] as usize;
            let n = ((ram[high] as u16 & 15) << 8) | ram[high + 1] as u16;
            // The manual forbids n=0 and n=1. Keep their output silent.
            step_phase(n)
        });
        let enabled: [bool; 3] = std::array::from_fn(|i| {
            control & 0x80 != 0 && control & (1 << i) != 0 && periods[i] != 0
        });
        for i in 0..3 {
            if enabled[i] {
                self.state.phase[i] %= periods[i];
            }
        }
        let direct = self.dac_on(control);
        let dac = ram[regs::SGDA as usize];
        let volumes: [i64; 3] = std::array::from_fn(|i| {
            let volume = ram[[regs::SG0L, regs::SG1L, regs::SG2L][i] as usize] & 31;
            if enabled[i] { i64::from(volume) } else { 0 }
        });
        let values = std::array::from_fn(|i| self.channel_value(i, ram));
        self.speaker.note_edges(volumes, values);
        let mut remaining = cycles as u64 * CPU_CYCLE_PHASE;
        while remaining > 0 {
            let mut span = remaining.min(MASTER_HZ - self.state.sample_phase);
            for i in 0..3 {
                if enabled[i] {
                    span = span.min(periods[i] - self.state.phase[i]);
                }
            }
            // Without the mix option, DAC mode needs every tone channel off,
            // so at most one of the two parts below is non-zero.
            let dac_level = if direct { (dac as i64 - 128) * 2 } else { 0 };
            let level = dac_level
                + (0..3)
                    .filter(|&i| enabled[i])
                    .map(|i| self.channel_value(i, ram) * volumes[i])
                    .sum::<i64>();
            self.state.integral += level * span as i64;
            self.speaker.update(direct, dac, level);
            self.speaker.advance(span);
            self.state.sample_phase += span;
            remaining -= span;
            for i in 0..3 {
                if enabled[i] {
                    self.state.phase[i] += span;
                    if self.state.phase[i] == periods[i] {
                        self.state.phase[i] = 0;
                        if i < 2 {
                            self.state.position[i] = (self.state.position[i] + 1) & 31;
                        } else {
                            let feedback = (self.state.noise ^ (self.state.noise >> 1)) & 1;
                            self.state.noise = (self.state.noise >> 1) | (feedback << 14);
                        }
                    }
                }
            }
            if self.state.sample_phase == MASTER_HZ {
                let sample = (self.state.integral * 32767 / (256 * MASTER_HZ as i64))
                    .clamp(i16::MIN as i64, i16::MAX as i64) as i16;
                let speaker = self.speaker.finish_sample(self.state.integral);
                if self.capture {
                    if self.samples.len() == QUEUE_LIMIT {
                        self.samples.pop_front();
                        self.dropped += 1;
                    }
                    self.samples.push_back((sample, speaker));
                }
                self.state.sample_phase = 0;
                self.state.integral = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::RAM_SIZE;

    fn wave_ram() -> [u8; RAM_SIZE] {
        let mut ram = [0; RAM_SIZE];
        ram[regs::SGC as usize] = 0x81;
        ram[regs::SG0L as usize] = 31;
        ram[regs::SG0TL as usize] = 101;
        ram[regs::SG0W0 as usize..regs::SG0W0 as usize + 16].fill(0x78);
        ram
    }

    #[test]
    fn wave_is_signed_low_nibble_first_and_steps_every_n_minus_1_peripheral_cycles() {
        let mut audio = Audio::default();
        let ram = wave_ram();
        audio.set_capture(true);
        // 100 cycles at 5 MHz are 110.592 CPU cycles.
        audio.tick(110, &ram);
        assert_eq!(audio.state.position[0], 0);
        assert!(audio.state.integral < 0);
        audio.tick(1, &ram);
        assert_eq!(audio.state.position[0], 1);
        audio.tick(110, &ram);
        assert_eq!(audio.state.position[0], 1);
        audio.tick(1, &ram);
        assert_eq!(audio.state.position[0], 2);
    }

    #[test]
    fn timing_is_independent_of_tick_chunking() {
        let ram = wave_ram();
        let mut a = Audio::default();
        let mut b = Audio::default();
        a.set_capture(true);
        b.set_capture(true);
        a.tick(100_003, &ram);
        for _ in 0..100_003 {
            b.tick(1, &ram);
        }
        assert_eq!(a.state, b.state);
        assert_eq!(a.samples, b.samples);
        assert_eq!(
            a.samples.len(),
            (100_003 * SAMPLE_RATE as u64 / CPU_HZ) as usize
        );
    }

    #[test]
    fn dac_requires_exclusive_mode_and_master_enable() {
        let mut ram = [0; RAM_SIZE];
        let mut audio = Audio::default();
        audio.set_capture(true);
        ram[regs::SGC as usize] = 0x88;
        ram[regs::SGDA as usize] = 255;
        audio.tick(2304, &ram); // Exactly 20 samples.
        assert_eq!(audio.samples.len(), 20);
        assert!(audio.samples.iter().all(|&(s, _)| s == 32511));
        audio.clear_samples();
        ram[regs::SGC as usize] = 0x08;
        audio.tick(2304, &ram);
        assert!(audio.samples.iter().all(|&(s, _)| s == 0));
    }

    /// Raw samples from 2304 cycles of `ram` with SGC set to `control`.
    fn raw_samples(ram: &[u8; RAM_SIZE], control: u8, mix: bool) -> Vec<i32> {
        let mut ram = *ram;
        ram[regs::SGC as usize] = control;
        let mut audio = Audio::default();
        audio.set_mix_dac_with_tones(mix);
        audio.set_capture(true);
        audio.tick(2304, &ram);
        audio.drain_samples().map(i32::from).collect()
    }

    #[test]
    fn mixing_adds_the_dac_to_enabled_tones_and_is_off_by_default() {
        let mut ram = wave_ram();
        // Quiet enough that the sum does not clip.
        ram[regs::SG0L as usize] = 8;
        ram[regs::SGDA as usize] = 150;
        assert!(!Audio::default().mixes_dac_with_tones());
        let tone = raw_samples(&ram, 0x81, false);
        let dac = raw_samples(&ram, 0x88, false);
        // Hardware: a tone bit silences the DAC.
        assert_eq!(raw_samples(&ram, 0x89, false), tone);
        let mixed = raw_samples(&ram, 0x89, true);
        assert!(dac.iter().all(|&s| s > 0));
        assert_eq!(mixed.len(), tone.len());
        for ((m, t), d) in mixed.iter().zip(&tone).zip(&dac) {
            assert!((m - (t + d)).abs() <= 1, "{m} != {t} + {d}");
        }
        // The DAC still needs the master enable and bit 3.
        assert_eq!(raw_samples(&ram, 0x09, true), vec![0; 20]);
        assert_eq!(raw_samples(&ram, 0x81, true), tone);
        // DAC mode without tones is unchanged.
        assert_eq!(raw_samples(&ram, 0x88, true), dac);
    }

    fn max_step(samples: &[i32]) -> i32 {
        samples
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .max()
            .unwrap_or(0)
    }

    /// Raw and speaker samples for a channel holding +7 that is cut from
    /// volume 31 to 0, then restarted at 31.
    fn note_cut(smooth: bool) -> (Vec<i16>, Vec<i32>) {
        let mut ram = wave_ram();
        ram[regs::SG0W0 as usize..regs::SG0W0 as usize + 16].fill(0x77);
        let mut audio = Audio::default();
        audio.set_smooth_note_edges(smooth);
        audio.set_capture(true);
        let mut speaker = Vec::new();
        let mut raw = Vec::new();
        for volume in [31, 0, 31] {
            ram[regs::SG0L as usize] = volume;
            audio.tick(23_040, &ram);
            for (r, s) in audio.samples.drain(..) {
                raw.push(r);
                speaker.push(s);
            }
        }
        (raw, speaker)
    }

    #[test]
    fn note_edge_smoothing_absorbs_volume_steps_and_is_off_by_default() {
        assert!(!Audio::default().smooth_note_edges());
        let (raw, hard) = note_cut(false);
        let (smooth_raw, smooth) = note_cut(true);
        assert_eq!(raw, smooth_raw, "raw PCM is unaffected");
        // Unsmoothed, the cut and the restart are full-size steps.
        let step = i32::from(raw[0]);
        assert!(step > 5000);
        assert!(max_step(&hard) >= step - 1);
        // Smoothed, the speaker signal moves only by the slow offset decay.
        assert!(max_step(&smooth) < step / 50, "{}", max_step(&smooth));
        // The fresh speaker absorbed the first note-on too, so compare with
        // the smoothed level just before the cut. While the note is cut the
        // speaker holds there and only drifts (the offset decays over
        // ~85 ms); after the restart the cut and restart offsets cancel, so
        // its distance from the raw level is what it was before the cut. A
        // sign error would be about two steps off.
        let segment = raw.len() / 3;
        let before = smooth[segment - 1];
        let held = smooth[segment + segment / 2];
        assert!((held - before).abs() < step / 10, "{held} vs {before}");
        let end = raw.len() - 1;
        let gap_before = before - hard[segment - 1];
        let gap_end = smooth[end] - hard[end];
        assert!((gap_end - gap_before).abs() < step / 20, "{gap_end} vs {gap_before}");
    }

    #[test]
    fn note_edge_smoothing_does_not_double_count_dac_mode_switches() {
        let speaker = |smooth: bool| {
            let mut ram = wave_ram();
            ram[regs::SGDA as usize] = 200;
            let mut audio = Audio::default();
            audio.set_capture(true);
            // The same start for both runs, then the option.
            audio.tick(23_040, &ram);
            audio.clear_samples();
            audio.set_smooth_note_edges(smooth);
            // Tones to direct DAC and back, volumes unchanged: the mode
            // switch absorption alone must decide the speaker signal.
            for control in [0x88, 0x81] {
                ram[regs::SGC as usize] = control;
                audio.tick(23_040, &ram);
            }
            audio.drain_speaker_samples().collect::<Vec<_>>()
        };
        assert_eq!(speaker(true), speaker(false));
    }

    #[test]
    fn speaker_absorbs_dac_mode_switches_without_changing_raw_pcm() {
        let mut ram = [0; RAM_SIZE];
        let mut audio = Audio::default();
        audio.set_capture(true);
        ram[regs::SGC as usize] = 0x88;
        audio.tick(2304, &ram);
        ram[regs::SGC as usize] = 0;
        audio.tick(2304, &ram);

        let (raw, speaker): (Vec<_>, Vec<_>) = audio.samples.iter().copied().unzip();
        assert!(raw[..20].iter().all(|&s| s == -32767));
        assert!(raw[20..].iter().all(|&s| s == 0));
        assert!(speaker.iter().all(|s| s.abs() < 500), "{speaker:?}");
        assert!(max_step(&speaker) < 50, "{speaker:?}");
    }

    #[test]
    fn speaker_hides_anti_pop_ramps_but_keeps_sample_content() {
        let mut ram = [0; RAM_SIZE];
        let mut audio = Audio::default();
        audio.set_capture(true);
        audio.set_smooth_sample_starts(false);
        ram[regs::SGC as usize] = 0x88;
        audio.tick(100, &ram);
        for value in 1..=128 {
            ram[regs::SGDA as usize] = value;
            audio.tick(24, &ram);
        }
        let ramp_in_end = audio.samples.len();
        for i in 0..200 {
            ram[regs::SGDA as usize] = if i % 2 == 0 { 88 } else { 168 };
            audio.tick(832, &ram);
        }
        let speech_end = audio.samples.len();
        for value in (0..168).rev() {
            ram[regs::SGDA as usize] = value;
            audio.tick(24, &ram);
        }
        ram[regs::SGC as usize] = 0;
        audio.tick(2304, &ram);

        let (raw, speaker): (Vec<_>, Vec<_>) = audio
            .samples
            .iter()
            .map(|&(raw, speaker)| (i32::from(raw), speaker))
            .unzip();
        assert!(
            max_step(&raw[..ramp_in_end]) > 1000,
            "ramp is visible in raw PCM"
        );
        assert!(
            max_step(&speaker[..ramp_in_end]) < 100,
            "{:?}",
            &speaker[..ramp_in_end]
        );
        assert!(
            max_step(&speaker[speech_end + 1..]) < 100,
            "{:?}",
            &speaker[speech_end..]
        );
        for i in ramp_in_end + 1..speech_end {
            assert!(
                (speaker[i] - raw[i]).abs() < 600,
                "{i}: {} {}",
                speaker[i],
                raw[i]
            );
        }
        assert!(max_step(&speaker[ramp_in_end + 1..speech_end]) > 10_000);
    }

    #[test]
    fn speaker_treats_slow_single_steps_as_sample_content() {
        let mut ram = [0; RAM_SIZE];
        let mut audio = Audio::default();
        audio.set_capture(true);
        audio.set_smooth_sample_starts(false);
        ram[regs::SGC as usize] = 0x88;
        ram[regs::SGDA as usize] = 128;
        audio.tick(832, &ram);
        ram[regs::SGDA as usize] = 129;
        audio.tick(2304, &ram);
        let (_, speaker) = *audio.samples.back().unwrap();
        assert_eq!(speaker, 255);
    }

    /// Parks the DAC at centre, then plays an 8 kHz stream that starts at
    /// full scale (like the boot jingle), stops, and starts again.
    fn sample_start_speaker(smooth: bool) -> (Vec<i32>, usize, usize) {
        let mut ram = [0; RAM_SIZE];
        let mut audio = Audio::default();
        audio.set_capture(true);
        audio.set_smooth_sample_starts(smooth);
        ram[regs::SGC as usize] = 0x88;
        ram[regs::SGDA as usize] = 128;
        audio.tick(20_000, &ram);
        let mut starts = Vec::new();
        for _ in 0..2 {
            starts.push(audio.samples.len());
            for i in 0..100 {
                ram[regs::SGDA as usize] = [213, 255, 240, 200][i % 4];
                audio.tick(691, &ram);
            }
            ram[regs::SGDA as usize] = 128;
            audio.tick(20_000, &ram);
        }
        let speaker = audio.drain_speaker_samples().collect();
        (speaker, starts[0], starts[1])
    }

    #[test]
    fn smooth_sample_starts_fade_in_then_match_the_unsmoothed_signal() {
        let (hard, first, second) = sample_start_speaker(false);
        let (smooth, ..) = sample_start_speaker(true);
        let fade = START_FADE_SAMPLES as usize;
        for start in [first, second] {
            let window = start.saturating_sub(4)..start + fade / 8;
            assert!(
                max_step(&hard[window.clone()]) > 8_000,
                "start pops unsmoothed"
            );
            assert!(
                max_step(&smooth[window.clone()]) < 3_000,
                "{:?}",
                &smooth[window]
            );
            assert_eq!(
                smooth[start + fade + 2..start + 700],
                hard[start + fade + 2..start + 700]
            );
        }
        assert_eq!(smooth[..first], hard[..first]);
    }

    #[test]
    fn smooth_sample_starts_leave_mid_stream_content_alone() {
        let (hard, first, _) = sample_start_speaker(false);
        let (smooth, ..) = sample_start_speaker(true);
        // The stream holds at full scale for more than the idle span only
        // between samples, so nothing after the first fade is touched.
        let after = first + START_FADE_SAMPLES as usize + 2;
        assert_eq!(smooth[after..first + 600], hard[after..first + 600]);
    }

    #[test]
    fn speaker_recovers_after_loading_an_unchanged_dac_mode() {
        let mut ram = [0; RAM_SIZE];
        ram[regs::SGC as usize] = 0x88;
        ram[regs::SGDA as usize] = 128;
        let mut original = Audio::default();
        original.set_capture(true);
        original.tick(31, &ram);
        let mut restored = Audio::default();
        restored.set_capture(true);
        restored.restore(
            original.state.clone(),
            ram[regs::SGC as usize],
            ram[regs::SGDA as usize],
        );
        original.tick(200, &ram);
        restored.tick(200, &ram);
        assert_eq!(
            original.drain_speaker_samples().collect::<Vec<_>>(),
            restored.drain_speaker_samples().collect::<Vec<_>>()
        );
    }

    #[test]
    fn noise_is_deterministic_and_has_full_lfsr_period() {
        let mut ram = [0; RAM_SIZE];
        ram[regs::SGC as usize] = 0x84;
        ram[regs::SG2L as usize] = 31;
        ram[regs::SG2TL as usize] = 2;
        let mut audio = Audio::default();
        let mut steps = 0;
        let mut last = audio.state.noise;
        // Steps last 1.1 CPU cycles, so each tick makes at most one.
        while steps < 32767 {
            audio.tick(1, &ram);
            assert_ne!(audio.state.noise, 0);
            if audio.state.noise != last {
                steps += 1;
                last = audio.state.noise;
                assert_eq!(audio.state.noise == 0x7fff, steps == 32767);
            }
        }
    }

    #[test]
    fn capture_is_bounded_and_does_not_affect_synthesis() {
        let ram = wave_ram();
        let mut a = Audio::default();
        let mut b = Audio::default();
        a.set_capture(true);
        a.tick(CPU_HZ as u32, &ram);
        b.tick(CPU_HZ as u32, &ram);
        assert_eq!(a.state, b.state);
        assert_eq!(a.samples.len(), QUEUE_LIMIT);
        assert_eq!(
            a.take_dropped_samples(),
            SAMPLE_RATE as u64 - QUEUE_LIMIT as u64
        );
        assert!(b.samples.is_empty());
    }

    #[test]
    fn register_masks_mixing_and_invalid_periods() {
        let mut ram = wave_ram();
        ram[regs::SG0TH as usize] = 0xf0;
        ram[regs::SG0L as usize] = 0xff;
        let mut masked = Audio::default();
        let mut reference = Audio::default();
        masked.tick(5000, &ram);
        reference.tick(5000, &wave_ram());
        assert_eq!(masked.state, reference.state);

        ram[regs::SGC as usize] = 0x87;
        ram[regs::SG0W0 as usize..regs::SG0W0 as usize + 16].fill(0x77);
        ram[regs::SG1W0 as usize..regs::SG1W0 as usize + 16].fill(0x77);
        ram[regs::SG1L as usize] = 31;
        ram[regs::SG2L as usize] = 31;
        ram[regs::SG1TL as usize] = 255;
        ram[regs::SG2TH as usize] = 15;
        ram[regs::SG2TL as usize] = 255;
        let mut audio = Audio::default();
        audio.set_capture(true);
        audio.tick(2304, &ram);
        assert!(audio.samples.iter().all(|&(s, _)| s == i16::MAX));
        for period in [0, 1] {
            ram[regs::SGC as usize] = 0x81;
            ram[regs::SG0TH as usize] = 0;
            ram[regs::SG0TL as usize] = period;
            audio.reset();
            audio.tick(2304, &ram);
            assert!(audio.samples.iter().all(|&(s, _)| s == 0));
        }
    }

    #[test]
    fn reset_and_mute_do_not_leave_stale_samples() {
        let ram = wave_ram();
        let mut audio = Audio::default();
        audio.set_capture(true);
        audio.tick(5000, &ram);
        assert!(!audio.samples.is_empty());
        audio.reset();
        assert_eq!(audio.state, AudioState::default());
        assert!(audio.samples.is_empty());
        audio.tick(5000, &ram);
        let state = audio.state.clone();
        audio.set_capture(false);
        assert_eq!(audio.state, state);
        assert!(audio.samples.is_empty());
    }
}
