use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use gc_core::audio::SAMPLE_RATE;

const CAPACITY: usize = SAMPLE_RATE as usize / 10;

#[derive(Default)]
struct Queue {
    samples: VecDeque<i16>,
    active: bool,
    volume: f32,
    played: u64,
}

pub struct AudioOutput {
    _stream: cpal::Stream,
    queue: Arc<Mutex<Queue>>,
    errors: mpsc::Receiver<String>,
}

impl AudioOutput {
    pub fn new() -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No default audio output device")?;
        let config = device
            .supported_output_configs()
            .map_err(|e| format!("Could not query audio formats: {e}"))?
            .find(|c| {
                c.min_sample_rate().0 <= SAMPLE_RATE
                    && c.max_sample_rate().0 >= SAMPLE_RATE
                    && matches!(
                        c.sample_format(),
                        cpal::SampleFormat::F32 | cpal::SampleFormat::I16 | cpal::SampleFormat::U16
                    )
            })
            .ok_or("Audio device does not support 48 kHz f32/i16/u16 playback")?
            .with_sample_rate(cpal::SampleRate(SAMPLE_RATE));
        let queue = Arc::new(Mutex::new(Queue::default()));
        let (sender, errors) = mpsc::channel();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&device, &config.into(), &queue, sender),
            cpal::SampleFormat::I16 => build::<i16>(&device, &config.into(), &queue, sender),
            cpal::SampleFormat::U16 => build::<u16>(&device, &config.into(), &queue, sender),
            _ => unreachable!("formats filtered above"),
        }?;
        stream
            .play()
            .map_err(|e| format!("Could not start audio: {e}"))?;
        Ok(Self {
            _stream: stream,
            queue,
            errors,
        })
    }

    pub fn clear(&self) -> Result<(), String> {
        self.queue
            .lock()
            .map_err(|e| format!("Audio queue lock failed: {e}"))?
            .samples
            .clear();
        Ok(())
    }

    pub fn submit(
        &self,
        samples: impl Iterator<Item = i16>,
        active: bool,
        volume: f32,
    ) -> Result<(), String> {
        let mut queue = self
            .queue
            .lock()
            .map_err(|e| format!("Audio queue lock failed: {e}"))?;
        queue.active = active;
        queue.volume = volume;
        if !active {
            queue.samples.clear();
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
                    let sample = if queue.active {
                        match queue.samples.pop_front() {
                            Some(sample) => {
                                queue.played += 1;
                                (sample as f32 * queue.volume) as i16
                            }
                            None => 0, // Host underrun: silence, never repeat stale game audio.
                        }
                    } else {
                        0
                    };
                    frame.fill(T::from_sample(sample));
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
    #[ignore = "requires a real default audio device"]
    fn device_consumes_pcm() {
        let output = AudioOutput::new().unwrap();
        output
            .submit(std::iter::repeat_n(0, 2400), true, 0.5)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(output.error().is_none());
        assert_eq!(output.queue.lock().unwrap().played, 2400);
    }
}
