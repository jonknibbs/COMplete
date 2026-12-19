use super::*;
use super::speaker::SpeakerFilter;
use crate::bus::RAM_SIZE;

pub(super) fn wave_ram() -> [u8; RAM_SIZE] {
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
        for (r, [s, _]) in audio.samples.drain(..) {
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

    let (raw, speaker): (Vec<_>, Vec<_>) = audio.samples.iter().map(|&(r, [s, _])| (r, s)).unzip();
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
        .map(|&(raw, [speaker, _])| (i32::from(raw), speaker))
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
    let (_, [speaker, _]) = *audio.samples.back().unwrap();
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

/// The speaker signal through the host's AC coupling, as played.
fn ac_coupled(speaker: &[i32]) -> Vec<f32> {
    let mut filter = SpeakerFilter::default();
    speaker.iter().map(|&s| filter.process(s)).collect()
}

#[test]
fn smooth_sample_starts_do_not_thump_through_the_ac_coupling() {
    let (hard, first, second) = sample_start_speaker(false);
    let (smooth, ..) = sample_start_speaker(true);
    let (hard, smooth) = (ac_coupled(&hard), ac_coupled(&smooth));
    let peak = |s: &[f32], start: usize| s[start..start + 48].iter().fold(0f32, |m, v| m.max(v.abs()));
    for start in [first, second] {
        // Unsmoothed, the jump from centre to near full scale comes through
        // the coupling as a thump of about half full scale; a few
        // milliseconds' fade-in (the old smoothing) still left 17,000.
        assert!(peak(&hard, start) > 20_000.0, "start pops unsmoothed");
        let smooth_peak = peak(&smooth, start);
        assert!(smooth_peak < 4_000.0, "{smooth_peak}");
    }
}

#[test]
fn smooth_sample_starts_leave_the_content_after_the_window_alone() {
    let (hard, first, _) = sample_start_speaker(false);
    let (smooth, ..) = sample_start_speaker(true);
    // After the 4 ms window the two differ only by the decaying offset,
    // which changes by a fraction of a percent of itself per sample.
    let after = first + 4 * SAMPLE_RATE as usize / 1000 + 1;
    let difference: Vec<i32> = (after..first + 600).map(|i| smooth[i] - hard[i]).collect();
    assert!(difference[0] < -10_000, "the start's level is absorbed");
    for pair in difference.windows(2) {
        assert!((pair[1] - pair[0]).abs() <= 8, "{pair:?}");
    }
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

/// FNV-1a over the little-endian bytes of `values`.
pub(super) fn fnv(values: impl Iterator<Item = i64>) -> u64 {
    values.fold(0xcbf2_9ce4_8422_2325, |hash, v| {
        v.to_le_bytes()
            .iter()
            .fold(hash, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
    })
}

/// A fixed register script touching every part of the mixer and the
/// speaker model: three tone channels with note cuts, noise, a DAC ramp,
/// an 8 kHz stream, mode switches, and a sample start.
pub(super) fn golden_script(audio: &mut Audio) -> (Vec<i16>, Vec<[i32; 2]>) {
    let mut ram = wave_ram();
    ram[regs::SG1W0 as usize..regs::SG1W0 as usize + 16]
        .copy_from_slice(&[0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc, 0xfe, 0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01]);
    ram[regs::SG1L as usize] = 20;
    ram[regs::SG1TL as usize] = 37;
    ram[regs::SG2L as usize] = 9;
    ram[regs::SG2TL as usize] = 200;
    audio.set_capture(true);
    let mut raw = Vec::new();
    let mut speaker = Vec::new();
    let mut run = |audio: &mut Audio, ram: &[u8; RAM_SIZE], cycles: u32| {
        audio.tick(cycles, ram);
        for (r, frame) in audio.samples.drain(..) {
            raw.push(r);
            speaker.push(frame);
        }
    };
    for (control, volume) in [(0x87, 31), (0x87, 0), (0x83, 31), (0x81, 12)] {
        ram[regs::SGC as usize] = control;
        ram[regs::SG0L as usize] = volume;
        run(audio, &ram, 7_001);
    }
    ram[regs::SGC as usize] = 0x88;
    for value in 128..=160 {
        ram[regs::SGDA as usize] = value;
        run(audio, &ram, 30);
    }
    for i in 0..400u32 {
        ram[regs::SGDA as usize] = (38 + i * 37 % 181) as u8;
        run(audio, &ram, 691);
    }
    ram[regs::SGC as usize] = 0x83;
    run(audio, &ram, 9_000);
    ram[regs::SGC as usize] = 0x88;
    ram[regs::SGDA as usize] = 250;
    run(audio, &ram, 20_000);
    for i in 0..100u32 {
        ram[regs::SGDA as usize] = if i % 2 == 0 { 40 } else { 220 };
        run(audio, &ram, 625);
    }
    (raw, speaker)
}

/// Golden output of the mixer and the default speaker model. The raw mix
/// and the default speaker signal (what "Accurate" plays) must not change
/// unless the emulated sound itself is meant to change.
#[test]
fn golden_mixer_and_speaker_output() {
    let mut audio = Audio::default();
    let (raw, speaker) = golden_script(&mut audio);
    let raw_hash = fnv(raw.iter().map(|&s| i64::from(s)));
    let speaker_hash = fnv(speaker.iter().map(|&[s, _]| i64::from(s)));
    let mut notes = Audio::default();
    notes.set_smooth_note_edges(true);
    notes.set_smooth_sample_starts(false);
    let (_, notes_speaker) = golden_script(&mut notes);
    let notes_hash = fnv(notes_speaker.iter().map(|&[s, _]| i64::from(s)));
    assert_eq!(
        (raw.len(), raw_hash, speaker_hash, notes_hash),
        (3445, 18273879549045219076, 11100588028997710378, 13753772918250871477)
    );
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
