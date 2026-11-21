//! SM8521 sound generation. Timing and signed wave data follow Sharp's manual,
//! pp. 41-44. SG2's undocumented feedback circuit uses an experimental 15-bit
//! maximal-length LFSR; it is not a verified hardware noise sequence.

use std::collections::VecDeque;

use crate::regs;
use crate::system::CPU_HZ;

pub const SAMPLE_RATE: u32 = 48_000;
pub(crate) const MASTER_HZ: u64 = CPU_HZ * 2;
pub(crate) const MAX_PHASE: u64 = 4094 * SAMPLE_RATE as u64;
const QUEUE_LIMIT: usize = SAMPLE_RATE as usize / 10;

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
    samples: VecDeque<i16>,
    dropped: u64,
}

impl Audio {
    /// Capture output at 48 kHz, mono signed PCM. Synthesis always advances even
    /// without capture, so enabling playback never changes machine behavior.
    pub fn set_capture(&mut self, enabled: bool) {
        self.capture = enabled;
        self.clear_samples();
    }

    pub fn drain_samples(&mut self) -> impl Iterator<Item = i16> + '_ {
        self.samples.drain(..)
    }

    pub fn clear_samples(&mut self) {
        self.samples.clear();
        self.dropped = 0;
    }

    /// Samples lost because a consumer did not drain the bounded output queue.
    pub fn take_dropped_samples(&mut self) -> u64 {
        std::mem::take(&mut self.dropped)
    }

    pub(crate) fn reset(&mut self) {
        self.state = AudioState::default();
        self.clear_samples();
    }

    pub(crate) fn restore(&mut self, state: AudioState) {
        self.state = state;
        self.clear_samples();
    }

    pub(crate) fn tick(&mut self, cycles: u32, ram: &[u8; crate::memory::RAM_SIZE]) {
        let control = ram[regs::SGC as usize];
        let periods: [u64; 3] = std::array::from_fn(|i| {
            let high = [regs::SG0TH, regs::SG1TH, regs::SG2TH][i] as usize;
            let n = ((ram[high] as u16 & 15) << 8) | ram[high + 1] as u16;
            // The manual forbids n=0 and n=1. Keep their output silent.
            u64::from(n.saturating_sub(1)) * SAMPLE_RATE as u64
        });
        let enabled: [bool; 3] = std::array::from_fn(|i| {
            control & 0x80 != 0 && control & (1 << i) != 0 && periods[i] != 0
        });
        for i in 0..3 {
            if enabled[i] {
                self.state.phase[i] %= periods[i];
            }
        }
        let mut remaining = cycles as u64 * 2 * SAMPLE_RATE as u64;
        while remaining > 0 {
            let mut span = remaining.min(MASTER_HZ - self.state.sample_phase);
            for i in 0..3 {
                if enabled[i] {
                    span = span.min(periods[i] - self.state.phase[i]);
                }
            }
            let mut level = 0i64;
            if control & 0x8f == 0x88 {
                level = (ram[regs::SGDA as usize] as i64 - 128) * 2;
            } else {
                for (i, &on) in enabled.iter().enumerate() {
                    if !on {
                        continue;
                    }
                    let value = if i < 2 {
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
                    };
                    let volume = ram[[regs::SG0L, regs::SG1L, regs::SG2L][i] as usize] & 31;
                    level += value * volume as i64;
                }
            }
            self.state.integral += level * span as i64;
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
                if self.capture {
                    if self.samples.len() == QUEUE_LIMIT {
                        self.samples.pop_front();
                        self.dropped += 1;
                    }
                    self.samples.push_back(sample);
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
    use crate::memory::RAM_SIZE;

    fn wave_ram() -> [u8; RAM_SIZE] {
        let mut ram = [0; RAM_SIZE];
        ram[regs::SGC as usize] = 0x81;
        ram[regs::SG0L as usize] = 31;
        ram[regs::SG0TL as usize] = 101;
        ram[regs::SG0W0 as usize..regs::SG0W0 as usize + 16].fill(0x78);
        ram
    }

    #[test]
    fn wave_is_signed_low_nibble_first_and_uses_crystal_clock() {
        let mut audio = Audio::default();
        let ram = wave_ram();
        audio.set_capture(true);
        audio.tick(50, &ram);
        assert_eq!(audio.state.position[0], 1);
        assert!(audio.state.integral < 0);
        audio.tick(50, &ram);
        assert_eq!(audio.state.position[0], 2);
        assert_eq!(audio.state.phase[0], 0);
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
        assert!(audio.samples.iter().all(|&s| s == 32511));
        audio.clear_samples();
        ram[regs::SGC as usize] = 0x08;
        audio.tick(2304, &ram);
        assert!(audio.samples.iter().all(|&s| s == 0));
    }

    #[test]
    fn noise_is_deterministic_and_has_full_lfsr_period() {
        let mut ram = [0; RAM_SIZE];
        ram[regs::SGC as usize] = 0x84;
        ram[regs::SG2L as usize] = 31;
        ram[regs::SG2TL as usize] = 3;
        let mut audio = Audio::default();
        for _ in 0..32766 {
            audio.tick(1, &ram);
            assert_ne!(audio.state.noise, 0);
            assert_ne!(audio.state.noise, 0x7fff);
        }
        audio.tick(1, &ram);
        assert_eq!(audio.state.noise, 0x7fff);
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
        assert!(audio.samples.iter().all(|&s| s == i16::MAX));
        for period in [0, 1] {
            ram[regs::SGC as usize] = 0x81;
            ram[regs::SG0TH as usize] = 0;
            ram[regs::SG0TL as usize] = period;
            audio.reset();
            audio.tick(2304, &ram);
            assert!(audio.samples.iter().all(|&s| s == 0));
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
