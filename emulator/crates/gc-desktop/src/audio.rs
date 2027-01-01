use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use gc_core::audio::SAMPLE_RATE;
use gc_host::audio_output::{OutputProfile, OutputStage};

const CAPACITY: usize = SAMPLE_RATE as usize / 10;
/// Samples (25 ms) the queue gathers before it plays, at the start and after
/// it ran dry. The emulator hands over a frame's samples at a time, and a
/// frame that runs late (a heavy scene, a high CPU speed) would otherwise
/// empty the queue between them.
const PRIME: usize = SAMPLE_RATE as usize / 40;
/// Per-sample decay of the last value while the queue is dry, so an
/// underrun fades out over about a millisecond instead of clicking.
const DRY_FADE: f32 = 0.95;

#[derive(Default)]
struct Queue {
    /// Left and right speaker values (`Audio::drain_speaker_frames`).
    samples: VecDeque<[i32; 2]>,
    active: bool,
    volume: f32,
    played: u64,
    /// Whether the queue has gathered [`PRIME`] samples since it last ran dry.
    primed: bool,
    /// The last value played, faded out while the queue is dry.
    held: [f32; 2],
    stage: OutputStage,
    /// Emulated samples per device sample when the device does not run at
    /// [`SAMPLE_RATE`]; `None` plays them one for one.
    step: Option<f64>,
    /// How fast the game runs against real time when display sync moves it
    /// off (see `crate::pacing`); `None` at real time.
    speed: Option<f64>,
    /// How far the next device sample lies from `prev` towards `next`.
    phase: f64,
    prev: [f32; 2],
    next: [f32; 2],
}

impl Queue {
    /// The next emulated frame, filtered; when there is none, the last one
    /// fading to silence, until [`PRIME`] samples have gathered again.
    fn pop(&mut self) -> [f32; 2] {
        if self.active {
            self.primed |= self.samples.len() >= PRIME;
            if self.primed {
                if let Some(frame) = self.samples.pop_front() {
                    self.played += 1;
                    self.held = self.stage.process(frame);
                    return self.held;
                }
                self.primed = false;
            }
        } else {
            // Paused or cleared: build a reserve again on resuming.
            self.primed = false;
        }
        self.held = self.held.map(|v| v * DRY_FADE);
        self.held
    }

    /// The next device frame, left and right: an emulated one, or (at
    /// another device rate) a straight-line blend of the two around its time.
    fn next_frame(&mut self) -> [i16; 2] {
        let step = match (self.step, self.speed) {
            (None, None) => None,
            (step, speed) => Some(step.unwrap_or(1.0) * speed.unwrap_or(1.0)),
        };
        let value = match step {
            None => {
                // Kept for a smooth start should resampling begin.
                let value = self.pop();
                (self.prev, self.next) = (value, value);
                value
            }
            Some(step) => {
                self.phase += step;
                while self.phase >= 1.0 {
                    self.prev = self.next;
                    self.next = self.pop();
                    self.phase -= 1.0;
                }
                let t = self.phase as f32;
                [0, 1].map(|i| self.prev[i] + (self.next[i] - self.prev[i]) * t)
            }
        };
        value.map(|v| (v * self.volume).clamp(-32768.0, 32767.0) as i16)
    }
}

pub struct AudioOutput {
    _stream: cpal::Stream,
    queue: Arc<Mutex<Queue>>,
    errors: mpsc::Receiver<String>,
}

/// The devices to try, best first: on Linux PipeWire, if ALSA has its bridge,
/// since ALSA's default need not lead there. Then the system's default.
fn output_devices() -> Vec<cpal::Device> {
    let host = cpal::default_host();
    let pipewire = if cfg!(target_os = "linux") {
        // Listing a device opens it. ALSA lists the sound cards
        // ("hw:CARD=...") last: stop there, as they may be in use.
        host.devices().ok().and_then(|devices| {
            devices
                .map(|device| (device.name().unwrap_or_default(), device))
                .take_while(|(name, _)| !name.contains(':'))
                .find(|(name, _)| name == "pipewire")
                .map(|(_, device)| device)
        })
    } else {
        None
    };
    pipewire.into_iter().chain(host.default_output_device()).collect()
}

fn usable(format: cpal::SampleFormat) -> bool {
    matches!(
        format,
        cpal::SampleFormat::F32 | cpal::SampleFormat::I16 | cpal::SampleFormat::U16
    )
}

/// The format to play at [`SAMPLE_RATE`]: stereo if offered, else the
/// nearest to it. ALSA lists mono first.
fn config_at_48k(
    configs: impl Iterator<Item = cpal::SupportedStreamConfigRange>,
) -> Option<cpal::SupportedStreamConfig> {
    configs
        .filter(|c| {
            c.min_sample_rate().0 <= SAMPLE_RATE
                && c.max_sample_rate().0 >= SAMPLE_RATE
                && usable(c.sample_format())
        })
        .min_by_key(|c| c.channels().abs_diff(2))
        .map(|c| c.with_sample_rate(cpal::SampleRate(SAMPLE_RATE)))
}

impl AudioOutput {
    pub fn new() -> Result<Self, String> {
        let mut result = Err("No default audio output device".to_owned());
        for device in output_devices() {
            result = Self::open(&device);
            if result.is_ok() {
                break;
            }
        }
        result
    }

    fn open(device: &cpal::Device) -> Result<Self, String> {
        let configs = device
            .supported_output_configs()
            .map_err(|e| format!("Could not query audio formats: {e}"))?;
        // A shared-mode device may offer only its mix rate (44.1 kHz, say):
        // play at that rate and resample.
        let config = match config_at_48k(configs) {
            Some(config) => config,
            None => device
                .default_output_config()
                .ok()
                .filter(|c| usable(c.sample_format()))
                .ok_or("Audio device offers no f32/i16/u16 playback format")?,
        };
        let (rate, channels) = (config.sample_rate().0, config.channels());
        let queue = Arc::new(Mutex::new(Queue {
            step: (rate != SAMPLE_RATE).then(|| f64::from(SAMPLE_RATE) / f64::from(rate)),
            ..Queue::default()
        }));
        let (sender, errors) = mpsc::channel();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(device, &config.into(), &queue, sender),
            cpal::SampleFormat::I16 => build::<i16>(device, &config.into(), &queue, sender),
            cpal::SampleFormat::U16 => build::<u16>(device, &config.into(), &queue, sender),
            _ => unreachable!("formats filtered above"),
        }?;
        stream
            .play()
            .map_err(|e| format!("Could not start audio: {e}"))?;
        if cfg!(target_os = "linux") {
            // "pipewire" or "default": which way the sound goes, for reports.
            let name = device.name().unwrap_or_default();
            eprintln!("Sound: ALSA device {name}, {rate} Hz, {channels} channels");
        }
        Ok(Self {
            _stream: stream,
            queue,
            errors,
        })
    }

    pub fn clear(&self) -> Result<(), String> {
        let mut queue = self
            .queue
            .lock()
            .map_err(|e| format!("Audio queue lock failed: {e}"))?;
        queue.samples.clear();
        queue.primed = false;
        queue.stage = OutputStage::new(queue.stage.profile());
        Ok(())
    }

    pub fn submit(
        &self,
        samples: impl Iterator<Item = [i32; 2]>,
        active: bool,
        volume: f32,
        profile: OutputProfile,
        speed: f64,
    ) -> Result<(), String> {
        let mut queue = self
            .queue
            .lock()
            .map_err(|e| format!("Audio queue lock failed: {e}"))?;
        queue.active = active;
        queue.volume = volume;
        queue.speed = (speed != 1.0).then_some(speed);
        if queue.stage.profile() != profile {
            queue.stage = OutputStage::new(profile);
        }
        if !active {
            queue.samples.clear();
            queue.stage = OutputStage::new(profile);
            return Ok(());
        }
        let mut dropped = 0;
        for sample in samples {
            if queue.samples.len() == CAPACITY {
                queue.samples.pop_front();
                dropped += 1;
            }
            queue.samples.push_back(sample);
        }
        if dropped != 0 {
            return Err(format!("Audio buffer overrun: dropped {dropped} samples"));
        }
        Ok(())
    }

    pub fn error(&self) -> Option<String> {
        self.errors.try_iter().last()
    }
}

fn build<T: cpal::SizedSample + cpal::FromSample<i16>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    queue: &Arc<Mutex<Queue>>,
    errors: mpsc::Sender<String>,
) -> Result<cpal::Stream, String> {
    let channels = config.channels as usize;
    let queue = Arc::clone(queue);
    let callback_errors = errors.clone();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                let mut queue = match queue.lock() {
                    Ok(queue) => queue,
                    Err(error) => {
                        data.fill(T::from_sample(0));
                        let message = format!("Audio queue lock failed: {error}");
                        eprintln!("{message}");
                        let _ = callback_errors.send(message);
                        return;
                    }
                };
                for frame in data.chunks_mut(channels) {
                    // Mono devices and extra channels get the middle.
                    let [left, right] = queue.next_frame();
                    let middle = T::from_sample(((i32::from(left) + i32::from(right)) / 2) as i16);
                    match frame {
                        [l, r, rest @ ..] => {
                            *l = T::from_sample(left);
                            *r = T::from_sample(right);
                            rest.fill(middle);
                        }
                        _ => frame.fill(middle),
                    }
                }
            },
            move |error| {
                let message = format!("Audio output failed: {error}");
                eprintln!("{message}");
                let _ = errors.send(message);
            },
            None,
        )
        .map_err(|e| format!("Could not open audio stream: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaker_filter_removes_dc_without_clipping_before_filtering() {
        let mut filter = gc_core::audio::SpeakerFilter::default();
        assert!(filter.process(65_279) > 60_000.0);
        let mut output = 0.0;
        for _ in 0..SAMPLE_RATE / 10 {
            output = filter.process(65_279);
        }
        assert!(output.abs() < 0.01, "{output}");
        assert!(filter.process(32_767) < -30_000.0);
    }

    #[test]
    fn stereo_is_chosen_over_what_the_device_lists_first() {
        use cpal::{SampleFormat, SampleRate, SupportedBufferSize, SupportedStreamConfigRange};
        let chosen = |offers: &[(u16, u32, SampleFormat)]| {
            let configs = offers.iter().map(|&(channels, max, format)| {
                let size = SupportedBufferSize::Unknown;
                SupportedStreamConfigRange::new(channels, SampleRate(8_000), SampleRate(max), size, format)
            });
            config_at_48k(configs).map(|c| (c.channels(), c.sample_rate().0, c.sample_format()))
        };
        let (i16, f32) = (SampleFormat::I16, SampleFormat::F32);
        // As ALSA lists them: every channel count of one format, then the next.
        let alsa = [(1, 192_000, i16), (2, 192_000, i16), (6, 192_000, i16), (2, 192_000, f32)];
        assert_eq!(chosen(&alsa), Some((2, 48_000, i16)));
        // Stereo in a format or at a rate that cannot be used.
        let odd = [(2, 192_000, SampleFormat::U8), (2, 44_100, i16), (6, 48_000, f32)];
        assert_eq!(chosen(&odd), Some((6, 48_000, f32)));
        assert_eq!(chosen(&[(1, 48_000, i16)]), Some((1, 48_000, i16)));
        assert_eq!(chosen(&[(2, 44_100, i16)]), None);
    }

    #[test]
    fn queue_outputs_silence_on_underrun_and_does_not_repeat_samples() {
        let mut queue = Queue {
            active: true,
            volume: 0.5,
            ..Queue::default()
        };
        // A rising ramp, which the AC coupling passes as a steady level.
        queue.samples.extend((0..PRIME as i32).map(|i| [i * 40, -i * 40]));
        let mut last = [0; 2];
        for _ in 0..PRIME {
            last = queue.next_frame();
        }
        assert!(last[0] > 0 && last[1] < 0, "sides stay apart: {last:?}");
        assert_eq!(queue.played, PRIME as u64);
        // Dry: the last value fades out instead of dropping, then silence.
        let fading = queue.next_frame()[0];
        assert!(fading > 0 && fading < last[0], "{fading} vs {last:?}");
        for _ in 0..1_000 {
            queue.next_frame();
        }
        assert_eq!(queue.next_frame(), [0, 0]);
        assert!(!queue.primed);
        queue.active = false;
        queue.samples.extend(std::iter::repeat_n([1_000; 2], PRIME));
        assert_eq!(queue.next_frame(), [0, 0]);
    }

    #[test]
    fn queue_waits_for_a_reserve_before_playing_again() {
        let mut queue = Queue {
            active: true,
            volume: 1.0,
            ..Queue::default()
        };
        // A late frame: a trickle that would run dry at once is held back.
        queue.samples.extend(std::iter::repeat_n([10_000; 2], PRIME - 1));
        assert_eq!(queue.next_frame(), [0, 0]);
        assert_eq!(queue.played, 0);
        queue.samples.push_back([10_000; 2]);
        assert!(queue.next_frame()[0] > 0);
        assert_eq!(queue.played, 1);
        // A pause empties the queue; resuming waits for a reserve again.
        queue.active = false;
        queue.samples.clear();
        queue.next_frame();
        queue.active = true;
        queue.samples.push_back([10_000; 2]);
        queue.next_frame();
        assert_eq!(queue.played, 1, "no reserve yet");
    }

    #[test]
    fn queue_resamples_for_a_device_at_another_rate() {
        let mut queue = Queue {
            active: true,
            volume: 1.0,
            step: Some(48_000.0 / 44_100.0),
            ..Queue::default()
        };
        queue.samples.extend(std::iter::repeat_n([10_000; 2], 4_800));
        let out: Vec<i16> = (0..4_410).map(|_| queue.next_frame()[0]).collect();
        // 0.1 s of device time takes 0.1 s of emulated samples.
        assert!((4_790..=4_800).contains(&queue.played), "{}", queue.played);
        assert!(out.iter().any(|&s| s != 0), "the samples are heard");
    }

    #[test]
    fn queue_plays_faster_while_the_game_runs_faster() {
        let mut queue = Queue {
            active: true,
            volume: 1.0,
            speed: Some(1.0045),
            ..Queue::default()
        };
        queue.samples.extend(std::iter::repeat_n([10_000; 2], 6_000));
        for _ in 0..4_800 {
            queue.next_frame();
        }
        // 0.1 s of device time takes 0.45% more than 0.1 s of samples.
        assert!((4_820..=4_823).contains(&queue.played), "{}", queue.played);
    }

    #[test]
    #[ignore = "requires a real default audio device"]
    fn device_consumes_pcm() {
        let output = AudioOutput::new().unwrap();
        output
            .submit(
                std::iter::repeat_n([0; 2], 2400),
                true,
                0.5,
                OutputProfile::Accurate,
                1.0,
            )
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(output.error().is_none());
        assert_eq!(output.queue.lock().unwrap().played, 2400);
    }
}
