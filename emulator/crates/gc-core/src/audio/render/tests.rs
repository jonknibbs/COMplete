use super::super::tests::{golden_script, wave_ram};
use super::super::{Audio, regs};
use super::RenderOptions;
use crate::bus::RAM_SIZE;

fn options(f: impl FnOnce(&mut RenderOptions)) -> RenderOptions {
    let mut options = RenderOptions::default();
    f(&mut options);
    options
}

/// One option at a time, then all of them.
fn each_option() -> [RenderOptions; 5] {
    [
        options(|o| o.band_limited = true),
        options(|o| o.interpolate_samples = true),
        options(|o| o.smooth_waves = true),
        options(|o| o.stereo_width = 60),
        RenderOptions {
            band_limited: true,
            interpolate_samples: true,
            smooth_waves: true,
            stereo_width: 100,
        },
    ]
}

/// Left and right speaker values from `cycles` of `ram`, after `settle`
/// cycles that are thrown away.
fn render(options: RenderOptions, ram: &[u8; RAM_SIZE], settle: u32, cycles: u32) -> Vec<[i32; 2]> {
    let mut audio = Audio::default();
    audio.set_render_options(options);
    audio.set_capture(true);
    audio.tick(settle, ram);
    audio.clear_samples();
    let mut out = Vec::new();
    // In pieces, as the CPU ticks it (and to stay inside the queue limit).
    for _ in 0..cycles / 1000 {
        audio.tick(1000, ram);
        out.extend(audio.drain_speaker_frames());
    }
    out
}

fn left(frames: &[[i32; 2]]) -> Vec<f64> {
    frames.iter().map(|f| f64::from(f[0])).collect()
}

/// Amplitude of `hz` in `samples` (a single DFT bin, Hann window).
fn amplitude(samples: &[f64], hz: f64) -> f64 {
    let n = samples.len() as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, s) in samples.iter().enumerate() {
        let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n).cos();
        let phase = 2.0 * std::f64::consts::PI * hz * i as f64 / 48_000.0;
        re += s * w * phase.cos();
        im += s * w * phase.sin();
    }
    (re * re + im * im).sqrt() / n
}

fn db(ratio: f64) -> f64 {
    20.0 * ratio.log10()
}

#[test]
fn options_never_change_machine_state_or_the_raw_mix() {
    let mut plain = Audio::default();
    let (raw, _) = golden_script(&mut plain);
    for options in each_option() {
        let mut audio = Audio::default();
        audio.set_render_options(options);
        assert_eq!(audio.render_options(), options);
        let (enhanced_raw, frames) = golden_script(&mut audio);
        assert_eq!(enhanced_raw, raw, "{options:?}");
        assert_eq!(audio.state, plain.state, "{options:?}");
        assert_eq!(frames.len(), raw.len());
        assert!(frames.iter().all(|f| f[0].abs() < 200_000 && f[1].abs() < 200_000));
    }
    let mut audio = Audio::default();
    audio.set_render_options(options(|o| o.stereo_width = 50));
    assert!(audio.is_stereo());
    audio.set_render_options(RenderOptions::default());
    assert!(!audio.is_stereo());
    assert!(audio.renderer.is_none(), "all off is the default path");
}

/// An option that leaves a script's sources alone must reproduce the
/// default speaker signal, clicks and sample starts absorbed the same way.
#[test]
fn renderer_follows_the_speaker_model() {
    // Smooth waves leaves the DAC alone.
    let speaker = dac_script(RenderOptions::default());
    let frames = dac_script(options(|o| o.smooth_waves = true));
    assert_eq!(frames.len(), speaker.len());
    for (i, (f, s)) in frames.iter().zip(&speaker).enumerate() {
        assert!((f[0] - s[0]).abs() <= 8, "{i}: {f:?} vs {s:?}");
    }
    // Interpolating samples leaves the tones alone, note-edge smoothing
    // included.
    for smooth_notes in [false, true] {
        let mut plain = Audio::default();
        plain.set_smooth_note_edges(smooth_notes);
        let (_, speaker) = golden_script(&mut plain);
        let mut audio = Audio::default();
        audio.set_smooth_note_edges(smooth_notes);
        audio.set_render_options(options(|o| o.interpolate_samples = true));
        let (_, frames) = golden_script(&mut audio);
        // The script's first 28,004 cycles (243 samples) are tones alone.
        for i in 0..240 {
            assert!((frames[i][0] - speaker[i][0]).abs() <= 8, "{i}");
        }
    }
}

/// The DAC alone: an anti-pop ramp, a stream, mode switches to silence and
/// back, and a sample start after a pause.
fn dac_script(options: RenderOptions) -> Vec<[i32; 2]> {
    let mut audio = Audio::default();
    audio.set_render_options(options);
    audio.set_capture(true);
    let mut ram = [0; RAM_SIZE];
    let mut out = Vec::new();
    let mut run = |audio: &mut Audio, ram: &[u8; RAM_SIZE], cycles: u32| {
        audio.tick(cycles, ram);
        out.extend(audio.drain_speaker_frames());
    };
    ram[regs::SGC as usize] = 0x88;
    for value in 0..=128 {
        ram[regs::SGDA as usize] = value;
        run(&mut audio, &ram, 24);
    }
    for i in 0..300u32 {
        ram[regs::SGDA as usize] = (40 + i * 53 % 170) as u8;
        run(&mut audio, &ram, 691);
    }
    for control in [0x00, 0x88, 0x00, 0x88] {
        ram[regs::SGC as usize] = control;
        run(&mut audio, &ram, 5_000);
    }
    ram[regs::SGDA as usize] = 230;
    run(&mut audio, &ram, 20_000);
    out
}

#[test]
fn band_limiting_cuts_aliasing() {
    // A square wave at 13,021 Hz (steps of 12 peripheral cycles): its third
    // harmonic, 39,063 Hz, folds back to 8,937 Hz.
    let mut ram = wave_ram();
    ram[regs::SG0W0 as usize..regs::SG0W0 as usize + 8].fill(0x77);
    ram[regs::SG0W0 as usize + 8..regs::SG0W0 as usize + 16].fill(0x99);
    ram[regs::SG0TL as usize] = 13;
    let alias_hz = 48_000.0 - 3.0 * 5_000_000.0 / (12.0 * 32.0);
    let measure = |options| {
        let out = left(&render(options, &ram, 20_000, 110_000));
        let fundamental = amplitude(&out, 5_000_000.0 / (12.0 * 32.0));
        db(amplitude(&out, alias_hz) / fundamental)
    };
    let plain = measure(RenderOptions::default());
    let limited = measure(options(|o| o.band_limited = true));
    assert!(plain > -25.0, "the box filter aliases: {plain:.1} dB");
    assert!(limited < plain - 25.0, "{limited:.1} dB vs {plain:.1} dB");
}

#[test]
fn interpolated_samples_cut_the_staircase_images() {
    // A 1 kHz sine streamed at 8 kHz: holding each value makes images at
    // 7 and 9 kHz.
    let sine: Vec<u8> = (0..8)
        .map(|i| (128.0 + 100.0 * (f64::from(i) * std::f64::consts::PI / 4.0).sin()).round() as u8)
        .collect();
    let measure = |options: RenderOptions| {
        let mut audio = Audio::default();
        audio.set_render_options(options);
        audio.set_capture(true);
        let mut ram = [0; RAM_SIZE];
        ram[regs::SGC as usize] = 0x88;
        let mut out = Vec::new();
        for i in 0..4_000 {
            ram[regs::SGDA as usize] = sine[i % 8];
            audio.tick(691, &ram);
            if i > 400 {
                out.extend(audio.drain_speaker_frames());
            } else {
                audio.clear_samples();
            }
        }
        let out = left(&out);
        db(amplitude(&out, 7_000.0) / amplitude(&out, 1_000.0))
    };
    // Steps of 691 CPU cycles are 8,002 Hz; the image sits 2 Hz off 7 kHz.
    let held = measure(options(|o| o.smooth_waves = true));
    let smooth = measure(options(|o| o.interpolate_samples = true));
    assert!(held > -25.0, "{held:.1} dB");
    assert!(smooth < held - 12.0, "{smooth:.1} dB vs {held:.1} dB");
}

#[test]
fn smooth_waves_glide_between_steps() {
    // A slow triangle wave, -8 up to 7 and back, each step about 0.8 ms.
    let mut ram = wave_ram();
    let triangle: Vec<u8> = (0..16u8).map(|i| {
        let level = |p: u8| if p < 16 { p } else { 31 - p };
        level(2 * i).wrapping_sub(8) & 15 | (level(2 * i + 1).wrapping_sub(8) & 15) << 4
    }).collect();
    ram[regs::SG0W0 as usize..regs::SG0W0 as usize + 16].copy_from_slice(&triangle);
    ram[regs::SG0TH as usize] = 0x0f;
    ram[regs::SG0TL as usize] = 0xa0;
    let max_step = |options| {
        let out = render(options, &ram, 10_000, 200_000);
        out.windows(2).map(|w| (w[1][0] - w[0][0]).abs()).max().unwrap()
    };
    let stepped = max_step(options(|o| o.band_limited = true));
    let smooth = max_step(RenderOptions { band_limited: true, smooth_waves: true, ..Default::default() });
    assert!(stepped > 3_000, "{stepped}");
    assert!(smooth < stepped / 10, "{smooth} vs {stepped}");
}

#[test]
fn stereo_pans_the_tone_channels_and_centres_the_rest() {
    let width = options(|o| o.stereo_width = 100);
    let mut ram = wave_ram();
    let energy = |frames: &[[i32; 2]], side: usize| frames.iter().map(|f| f64::from(f[side]).powi(2)).sum::<f64>();
    // SG0 alone: all left at full width.
    let out = render(width, &ram, 10_000, 30_000);
    assert!(energy(&out, 0) > 1e9 && energy(&out, 1) < 1e6, "{} {}", energy(&out, 0), energy(&out, 1));
    // SG1 alone: all right.
    ram[regs::SGC as usize] = 0x82;
    ram[regs::SG1W0 as usize..regs::SG1W0 as usize + 16].fill(0x78);
    ram[regs::SG1L as usize] = 31;
    ram[regs::SG1TL as usize] = 101;
    let out = render(width, &ram, 10_000, 30_000);
    assert!(energy(&out, 1) > 1e9 && energy(&out, 0) < 1e6);
    // The DAC is centred.
    ram[regs::SGC as usize] = 0x88;
    ram[regs::SGDA as usize] = 200;
    let out = render(width, &ram, 10_000, 30_000);
    assert!(out.iter().all(|f| f[0] == f[1]));
    assert!(out.iter().any(|f| f[0] != 0));
}

/// Options turned on mid-sample, and a state restored mid-sample, must keep
/// the renderer in step with the mixer: before the mixer said where
/// sub-samples end, both went silent for good.
#[test]
fn renderer_keeps_in_step_when_started_mid_sample() {
    let ram = wave_ram();
    for options in each_option() {
        let mut audio = Audio::default();
        audio.set_capture(true);
        audio.tick(1_234, &ram);
        assert_ne!(audio.state.sample_phase, 0);
        audio.set_render_options(options);
        audio.clear_samples();
        audio.tick(20_000, &ram);
        let frames: Vec<_> = audio.drain_speaker_frames().collect();
        assert!(frames.iter().any(|f| f[0] != 0), "silent after enabling {options:?}");

        let state = audio.state.clone();
        let mut restored = Audio::default();
        restored.set_render_options(options);
        restored.set_capture(true);
        restored.restore(state, ram[regs::SGC as usize], ram[regs::SGDA as usize]);
        restored.tick(20_000, &ram);
        let frames: Vec<_> = restored.drain_speaker_frames().collect();
        assert!(frames.iter().any(|f| f[0] != 0), "silent after restoring {options:?}");
    }
}
