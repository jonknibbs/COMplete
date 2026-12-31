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
/// The loudest mixer level: three tones at full volume (8 x 31 each), and the
/// DAC (128 x 2), which the mix option adds to them.
pub(crate) const MAX_LEVEL: u64 = 3 * 8 * 31 + 128 * 2;
const QUEUE_LIMIT: usize = SAMPLE_RATE as usize / 10;

pub(crate) mod deferred;
pub(crate) mod overlap;
mod render;
mod speaker;
#[cfg(test)]
mod tests;

pub use render::RenderOptions;
pub use speaker::SpeakerFilter;
use overlap::{Cut, GhostChange, GhostSpan, Overlap};
use render::{Renderer, Voices};
use speaker::Speaker;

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

#[derive(Default)]
pub struct Audio {
    pub(crate) state: AudioState,
    capture: bool,
    /// Raw mix and the speaker signal's left and right sides.
    samples: VecDeque<(i16, [i32; 2])>,
    dropped: u64,
    speaker: Speaker,
    /// Enhanced rendering of the speaker signal, when any option is on.
    renderer: Option<Box<Renderer>>,
    /// Hear the DAC alongside enabled tone channels: the host setting
    /// (see [`Self::set_mix_dac_with_tones`]).
    mix_dac_setting: bool,
    /// The same, asked for by an active enhancement.
    mix_dac_requested: bool,
    /// Cut-off samples finishing as ghost voices (host-only).
    overlap: Overlap,
    /// The ghosts' sum integrated over the current output sample, for the
    /// speaker signal only.
    ghost_integral: i64,
    /// Cycles run but not yet mixed (see [`deferred`]).
    deferred: deferred::Deferred,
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
    /// offset, so values can briefly exceed i16. With stereo rendering this
    /// is the middle of the two sides.
    pub fn drain_speaker_samples(&mut self) -> impl Iterator<Item = i32> + '_ {
        self.samples
            .drain(..)
            .map(|(_, [left, right])| ((i64::from(left) + i64::from(right)) / 2) as i32)
    }

    /// Drain the speaker signal as left and right values, the same on both
    /// sides unless stereo rendering is on (see [`Self::is_stereo`]).
    pub fn drain_speaker_frames(&mut self) -> impl Iterator<Item = [i32; 2]> + '_ {
        self.samples.drain(..).map(|(_, frame)| frame)
    }

    /// Drain the raw mix together with the speaker signal's left and right
    /// values, for a host that checks both in one run.
    pub fn drain_mix_and_speaker(&mut self) -> impl Iterator<Item = (i16, [i32; 2])> + '_ {
        self.samples.drain(..)
    }

    /// Render the speaker signal with these host-only enhancements (all off
    /// by default). The raw mix, machine state and save states are
    /// unaffected. Changing the options restarts the renderer.
    pub fn set_render_options(&mut self, options: RenderOptions) {
        if options != self.render_options() {
            self.renderer = options.any().then(|| Box::new(Renderer::new(options)));
        }
    }

    /// Let a sample the BIOS player cuts off finish under the new one, in
    /// the speaker signal only (off by default; see [`overlap`]). The raw
    /// mix, machine state and save states are unaffected.
    pub fn set_overlap_samples(&mut self, enabled: bool) {
        self.overlap.enabled = enabled;
        self.drop_ghosts_unless_active();
    }

    pub fn overlap_samples(&self) -> bool {
        self.overlap.enabled
    }

    pub(crate) fn set_overlap_requested(&mut self, requested: bool) {
        self.overlap.requested = requested;
        self.drop_ghosts_unless_active();
    }

    fn drop_ghosts_unless_active(&mut self) {
        if !self.overlap.active() {
            self.overlap.stop();
        }
    }

    /// Whether cut-off samples finish as ghosts: the host setting or an
    /// active enhancement asks for it.
    pub fn overlaps_samples(&self) -> bool {
        self.overlap.active()
    }

    /// The sample player cut a sample off (see [`overlap`]).
    pub(crate) fn add_ghost(&mut self, cut: Cut) {
        self.overlap.add(cut);
    }

    /// The game stopped or paused its sound on purpose: ghosts stop.
    pub(crate) fn stop_ghosts(&mut self) {
        self.overlap.stop();
    }

    /// Whether SGC `control` lets the DAC be heard.
    pub(crate) fn dac_heard(&self, control: u8) -> bool {
        self.dac_on(control)
    }

    pub fn render_options(&self) -> RenderOptions {
        self.renderer.as_ref().map_or_else(RenderOptions::default, |r| r.options())
    }

    /// Whether the speaker signal's two sides can differ.
    pub fn is_stereo(&self) -> bool {
        self.render_options().stereo()
    }

    pub fn clear_samples(&mut self) {
        self.samples.clear();
        self.dropped = 0;
    }

    /// Absorb direct-DAC sample starts in the speaker signal (default on;
    /// see [`Speaker`]).
    /// Raw PCM and machine state are unaffected.
    pub fn set_smooth_sample_starts(&mut self, enabled: bool) {
        self.speaker.smooth_starts = enabled;
        if !enabled {
            self.speaker.start_left = 0;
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
        self.deferred = deferred::Deferred::default();
        self.speaker = Speaker::new(false, 0, self.speaker.smooth_starts, self.speaker.smooth_notes);
        self.restart_renderer();
        self.overlap.clear();
        self.ghost_integral = 0;
        self.clear_samples();
    }

    fn restart_renderer(&mut self) {
        if let Some(renderer) = &mut self.renderer {
            **renderer = Renderer::new(renderer.options());
        }
    }

    pub(crate) fn restore(&mut self, state: AudioState, control: u8, dac: u8) {
        // Version 2 states do not store the host-only speaker offset; assume
        // a settled speaker in the restored mode.
        let (starts, notes) = (self.speaker.smooth_starts, self.speaker.smooth_notes);
        self.speaker = Speaker::new(self.dac_on(control), dac, starts, notes);
        self.restart_renderer();
        self.overlap.clear();
        self.ghost_integral = 0;
        self.state = state;
        self.clear_samples();
    }

    /// Channel `i`'s current waveform value: a signed wave RAM nibble for
    /// SG0/SG1, the noise bit as 7 or -8 for SG2.
    fn channel_value(&self, i: usize, ram: &[u8; crate::bus::RAM_SIZE]) -> i64 {
        if i < 2 {
            wave_value(ram, i, self.state.position[i])
        } else if self.state.noise & 1 != 0 {
            7
        } else {
            -8
        }
    }

    /// What the renderer needs to know about the channels for one span.
    fn voices(&self, ram: &[u8; crate::bus::RAM_SIZE], volumes: [i64; 3], periods: [u64; 3], direct: bool) -> Voices {
        Voices {
            volumes,
            values: std::array::from_fn(|i| self.channel_value(i, ram)),
            next: std::array::from_fn(|i| wave_value(ram, i, (self.state.position[i] + 1) & 31)),
            phase: [self.state.phase[0], self.state.phase[1]],
            period: std::array::from_fn(|i| if volumes[i] != 0 { periods[i] } else { 0 }),
            direct,
            dac: ram[regs::SGDA as usize],
        }
    }

    /// Mixes `cycles` with the sound registers in `ram`. The machine goes
    /// through [`Self::run`], which calls this as rarely as it can.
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
        if self.renderer.is_some() {
            let voices = self.voices(ram, volumes, periods, direct);
            let smooth = self.speaker.smooth_notes;
            if let Some(renderer) = &mut self.renderer {
                renderer.note_edges(&voices, smooth);
            }
        }
        // Spans end at the renderer's sub-sample edges too; splitting a span
        // leaves the integral, and so the raw mix, unchanged.
        let sub = MASTER_HZ / self.renderer.as_ref().map_or(1, |r| r.oversample());
        let mut remaining = cycles as u64 * CPU_CYCLE_PHASE;
        while remaining > 0 {
            let mut span = remaining.min(sub - self.state.sample_phase % sub);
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
            let change = self.speaker.update(direct, dac, level);
            let ghost = self.ghost_span(span);
            if self.renderer.is_some() {
                let voices = self.voices(ram, volumes, periods, direct);
                let start_weight = self.speaker.start_weight();
                if let Some(renderer) = &mut self.renderer {
                    renderer.span(change, &voices, span, start_weight, ghost);
                }
            }
            self.speaker.advance(span);
            if !self.overlap.idle() {
                self.overlap.advance(span);
            }
            self.state.sample_phase += span;
            remaining -= span;
            if self.state.sample_phase.is_multiple_of(sub)
                && let Some(renderer) = &mut self.renderer
            {
                renderer.end_sub();
            }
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
                self.finish_sample();
            }
        }
    }

    /// The ghosts' part of the coming span of the speaker signal: their
    /// starts and ends are absorbed like DAC mode switches.
    fn ghost_span(&mut self, span: u64) -> GhostSpan {
        if self.overlap.idle() {
            return GhostSpan::SILENT;
        }
        let ghost = self.overlap.span();
        if let GhostChange::Jump(jump) = ghost.change {
            self.speaker.absorb(-jump);
        }
        self.ghost_integral += ghost.level * span as i64;
        ghost
    }

    /// Ends an output sample: queues the raw mix and the speaker signal.
    fn finish_sample(&mut self) {
        let sample = (self.state.integral * 32767 / (256 * MASTER_HZ as i64))
            .clamp(i16::MIN as i64, i16::MAX as i64) as i16;
        let speaker = self
            .speaker
            .finish_sample(self.state.integral + std::mem::take(&mut self.ghost_integral));
        let frame = match &mut self.renderer {
            Some(renderer) => renderer.finish_sample(),
            None => [speaker; 2],
        };
        if self.capture {
            if self.samples.len() == QUEUE_LIMIT {
                self.samples.pop_front();
                self.dropped += 1;
            }
            self.samples.push_back((sample, frame));
        }
        self.state.sample_phase = 0;
        self.state.integral = 0;
    }
}

/// SG0's or SG1's (`channel`) wave RAM nibble at `position`, signed.
fn wave_value(ram: &[u8; crate::bus::RAM_SIZE], channel: usize, position: u8) -> i64 {
    let base = [regs::SG0W0, regs::SG1W0][channel] as usize;
    let nibble = (ram[base + position as usize / 2] >> ((position & 1) * 4)) & 15;
    if nibble & 8 != 0 {
        nibble as i64 - 16
    } else {
        nibble as i64
    }
}
