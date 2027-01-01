//! ROM integration tests of the hardware model. Tests of patches,
//! enhancements and BIOS colour are in gc-enhance/tests/rom_boot.rs.

#[path = "common/roms.rs"]
mod roms;

use gc_core::crc32::crc32;
use gc_core::enhance::Registry;
use gc_core::{StopReason, System};
use gc_core::{regs, system::CPU_HZ};
use roms::*;

#[test]
fn disabling_bios_auto_power_off_keeps_the_console_awake() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::new(bios);
    assert!(system.auto_power_off_disable_supported());
    system.set_auto_power_off_disabled(true);

    for _ in 0..12_000 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }

    assert!(
        system.framebuffer().iter().any(|&pen| pen != 0),
        "the BIOS turned off despite auto power-off being disabled"
    );
}

/// Whether a game that looks for the BIOS power-off routine at `26C5`, as
/// homebrew with its own idle timer does, finds it.
fn game_finds_power_off(system: &mut System) -> bool {
    use gc_core::bus::{Bank, BankSource};
    let banks = std::mem::replace(
        &mut system.bus_mut().banks_mut()[0],
        Bank {
            source: BankSource::Kernel,
            offset: 0x4000,
        },
    );
    let bytes = [0x26C5, 0x26C6, 0x26C7, 0x26C8]
        .map(|addr| gc_core::cpu::Bus::read(system.bus_mut(), addr));
    system.bus_mut().banks_mut()[0] = banks;
    bytes == [0x00, 0x00, 0x39, 0x80]
}

#[test]
fn games_find_the_bios_power_off_only_around_a_power_press_when_it_is_disabled() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::new(bios);
    system.run_frame();
    assert!(game_finds_power_off(&mut system));
    system.set_auto_power_off_disabled(true);
    assert!(!game_finds_power_off(&mut system));

    system.input_mut().buttons = gc_core::bus::button::POWER;
    system.run_frame();
    system.input_mut().buttons = 0;
    system.run_frame();
    assert!(game_finds_power_off(&mut system), "a slow game acts after the release");
    for _ in 0..60 {
        system.run_frame();
    }
    assert!(!game_finds_power_off(&mut system));
}

#[test]
fn the_known_bios_is_switched_off_by_power_and_on_again() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::new(bios);
    let mut run = |frames, buttons| {
        system.input_mut().buttons = buttons;
        for _ in 0..frames {
            system.run_frame();
            assert!(buttons != 0 || system.frame() > 1400 || !system.switched_off());
        }
        system.switched_off()
    };
    let power = gc_core::bus::button::POWER;
    assert!(!run(1400, 0), "nor at any time during the start-up");
    run(6, power);
    assert!(run(120, 0));
    run(6, power);
    assert!(!run(120, 0));
}

#[test]
fn graphics_tracing_preserves_known_bios_instruction_trace() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut plain = System::new(bios.clone());
    let mut traced = System::new(bios);
    plain.add_write_watch((0, u16::MAX));
    traced.add_write_watch((0, u16::MAX));
    traced.set_graphics_tracing(true);
    for step in 0..100_000 {
        assert_eq!(traced.step(), plain.step(), "step {step}");
        assert_eq!(traced.cpu().pc, plain.cpu().pc, "PC at step {step}");
        assert_eq!(
            traced.cpu().last_pc,
            plain.cpu().last_pc,
            "last PC at step {step}"
        );
        assert_eq!(
            traced.cpu().reg_ram,
            plain.cpu().reg_ram,
            "registers at step {step}"
        );
        assert_eq!(
            traced.cpu().iflags,
            plain.cpu().iflags,
            "interrupts at step {step}"
        );
        assert_eq!(traced.cycles(), plain.cycles(), "cycles at step {step}");
        assert_eq!(
            traced.take_watch_hit(),
            plain.take_watch_hit(),
            "first bus write at step {step}"
        );
    }
    assert_eq!(traced.save_state(), plain.save_state());
}

#[test]
fn boot_speech_dac_pacing_uses_the_peripheral_clock() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::new(bios);
    system.set_write_watches(vec![(regs::SGDA, regs::SGDA), (regs::TM1D, regs::TM1D)]);
    let mut first = None;
    let mut last = None;
    let mut samples = 0u64;
    let mut completed = false;
    while system.cycles() < CPU_HZ * 6 {
        system.step();
        let Some(hit) = system.take_watch_hit() else {
            continue;
        };
        if hit.addr == regs::SGDA && system.bus().reg(regs::SGC) & 0x8f == 0x88 {
            first.get_or_insert(system.cycles());
            last = Some(system.cycles());
            samples += 1;
        } else if hit.addr == regs::TM1D && hit.value == 0x18 && first.is_some() {
            completed = true;
            break;
        }
    }
    assert!(completed, "the first BIOS speech segment did not complete");
    let duration = (last.unwrap() - first.unwrap()) as f64 / CPU_HZ as f64;
    // Measured regression bounds, not a claim of hardware-perfect speech;
    // with the 5 MHz timer clock the boot chord's partials match a hardware
    // recording within about 1%. Latched interrupts deliver every Timer1
    // sample request; dropping the ones that arrive while masked (MAME)
    // stretched this further.
    assert!(
        (3.0..3.2).contains(&duration),
        "boot speech duration: {duration:.6}s"
    );
    assert!(
        samples as f64 / duration > 5500.0,
        "boot DAC updates are too slow"
    );
}

#[test]
fn boot_speech_dac_ramps_do_not_step_the_speaker() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::new(bios);
    system.audio_mut().set_capture(true);
    let mut was_direct = false;
    let mut started = None;
    let mut stopped = None;
    let mut samples = Vec::new();
    while system.cycles() < CPU_HZ * 5 {
        system.step();
        samples.extend(system.audio_mut().drain_speaker_samples());
        let direct = system.bus().reg(regs::SGC) & 0x8f == 0x88;
        if !was_direct && direct && started.is_none() {
            started = Some(samples.len());
        }
        if was_direct && !direct && started.is_some() {
            stopped = Some(samples.len());
        }
        was_direct = direct;
        if stopped.is_some_and(|stop| samples.len() >= stop + 8) {
            break;
        }
    }
    let started = started.expect("the first BIOS speech segment did not start");
    let stopped = stopped.expect("the first BIOS speech segment did not stop");
    assert!(samples.len() >= stopped + 8, "no post-shutdown samples");
    let max_step = |window: &[i32]| {
        window
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .max()
            .unwrap()
    };
    // The BIOS ramps SGDA 0->128 and back to 0 over about 27 samples. Before
    // ramp suppression, each ramp moved the speaker about 1,200 per sample.
    let ramp_in = max_step(&samples[started.saturating_sub(4)..started + 20]);
    assert!(ramp_in < 300, "start-up ramp step was {ramp_in}");
    let ramp_out = max_step(&samples[stopped - 12..stopped + 8]);
    assert!(ramp_out < 300, "shutdown ramp step was {ramp_out}");
}

#[test]
fn corrected_timer_clock_still_launches_representative_cartridges() {
    let Some(bios) = known_bios() else {
        return;
    };
    for filename in [
        "Lights Out (1997) (71-735).tgc",
        "Sonic Jam (1998) (71-734).tgc",
    ] {
        let path = rom_dir().join(filename);
        if !path.exists() {
            skip(&format!("missing {}", path.display()));
            continue;
        }
        let mut system = System::new(bios.clone());
        system.insert_cart(0, gc_core::Cart::load(&path).unwrap());
        let mut entered_cart = false;
        while system.frame() < 1800 {
            if (1200..1260).contains(&system.frame()) {
                system.bus_mut().input_mut().set_stylus_pixel(30, 40);
            } else {
                system.bus_mut().input_mut().stylus = None;
            }
            assert_eq!(system.run_frame(), StopReason::Done);
            let pc = system.cpu().pc;
            if (0x2000..0xa000).contains(&pc)
                && system.bus().banks()[((pc - 0x2000) >> 13) as usize].source
                    == gc_core::bus::BankSource::Cart(0)
            {
                entered_cart = true;
                break;
            }
        }
        assert!(entered_cart, "{filename} did not enter cartridge code");
    }
}

/// The BIOS inactivity countdown in RAM. It starts at 0x5A and powers the
/// console off at zero, about 12,000 idle frames. The tests below set it to
/// [`IDLE_COUNTDOWN_NEAR_END`] instead of waiting that long.
const BIOS_IDLE_COUNTDOWN: u16 = 0x012F;
const IDLE_COUNTDOWN_NEAR_END: u8 = 2;

/// Idle frames after which the BIOS has powered off an untouched game whose
/// countdown was set to [`IDLE_COUNTDOWN_NEAR_END`] (it takes about 200).
const LIGHTS_OUT_IDLE_FRAMES: u64 = 600;

/// Lights Out on an active board with the stylus lifted and auto power-off at
/// its default, plus the board's framebuffer CRC32.
fn lights_out_idle_board() -> Option<(System, u32)> {
    let (bios, cart) = lights_out()?;
    let (mut system, _) = run_lights_out(Registry::NONE, &bios, cart, 2620, 0..0);
    system.bus_mut().input_mut().stylus = None;
    assert!(!system.auto_power_off_disabled());
    assert_eq!(
        system.frame_owner(),
        gc_core::presentation::FrameOwner::Cartridge
    );
    assert!(system.framebuffer().iter().any(|&pen| pen != 0), "a board is shown");
    let board = crc32(&system.framebuffer()[..]);
    Some((system, board))
}

#[test]
fn lights_out_auto_power_off_can_be_disabled_during_gameplay() {
    let Some((mut system, board)) = lights_out_idle_board() else {
        return;
    };
    let end = system.frame() + LIGHTS_OUT_IDLE_FRAMES;
    system.set_auto_power_off_disabled(true);
    system.poke(BIOS_IDLE_COUNTDOWN, IDLE_COUNTDOWN_NEAR_END);
    while system.frame() < end {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_ne!(system.bus().reg(regs::LCDC) & 0x80, 0);
    assert_eq!(
        crc32(&system.framebuffer()[..]),
        board,
        "Lights Out should remain on its active board after inactivity"
    );

    let tap = system.frame();
    run_bios_tap(&mut system, &[(tap, 18, 18)], tap + 90);
    assert_ne!(
        crc32(&system.framebuffer()[..]),
        board,
        "the board should still respond to touch"
    );
}

// Split from the test above so the two idle runs go in parallel.
#[test]
fn lights_out_auto_power_off_stays_enabled_by_default() {
    let Some((mut system, _)) = lights_out_idle_board() else {
        return;
    };
    let state = system.save_state();
    let end = system.frame() + LIGHTS_OUT_IDLE_FRAMES;
    // Turning the option on and off again, then restoring a state, must leave
    // the normal power-off in force.
    system.set_auto_power_off_disabled(true);
    system.set_auto_power_off_disabled(false);
    system.load_state(&state).unwrap();
    system.poke(BIOS_IDLE_COUNTDOWN, IDLE_COUNTDOWN_NEAR_END);
    while system.frame() < end {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.bus().reg(regs::LCDC) & 0x80, 0);
    assert!(
        system.framebuffer().iter().all(|&pen| pen == 0),
        "normal inactivity power-off should remain enabled by default"
    );
}

fn batman_gameplay() -> Option<System> {
    batman_route(Registry::NONE, false)
}

#[test]
fn batman_hero_select_survives_timed_dma() {
    // With DMA timing, contention once also slowed interrupt handlers. The
    // hero-select PCM sound then starved the game tick, which re-entered on
    // the same register bank, walked through internal RAM and corrupted the
    // kernel key-queue pointer; the misread key code 0x88 powered off.
    let Some(mut system) = batman_route(Registry::NONE, true) else {
        return;
    };
    let lives = system.bus().ram()[0x2C1];
    assert_eq!(lives, 3, "gameplay not reached");
    let mut page = system.bus().reg(regs::LCDC) & 0x40;
    let mut flipped = 0;
    for _ in 0..120 {
        assert_eq!(system.run_frame(), StopReason::Done);
        let now = system.bus().reg(regs::LCDC) & 0x40;
        flipped += usize::from(now != page);
        page = now;
        assert!(
            !(0x26C5..0x2720).contains(&system.cpu().pc),
            "BIOS power-off at {:04X}",
            system.cpu().pc
        );
    }
    assert!(flipped > 20, "only {flipped} game updates in gameplay");
}

/// Runs `frames` frames and counts the LCD page flips (game updates).
fn page_flips(system: &mut System, frames: usize) -> usize {
    let mut page = system.bus().reg(regs::LCDC) & 0x40;
    let mut flipped = 0;
    for _ in 0..frames {
        assert_eq!(system.run_frame(), StopReason::Done);
        let now = system.bus().reg(regs::LCDC) & 0x40;
        flipped += usize::from(now != page);
        page = now;
    }
    flipped
}

#[test]
fn batman_matches_hardware_update_rate() {
    let Some(mut system) = batman_gameplay() else {
        return;
    };
    // A hardware recording of a scrolling scene with an enemy shows about 20
    // updates per second, one every third vblank. The game loop waits on a
    // software timer counted down by Timer1, so with the fitted timer clock
    // instant DMA (as in MAME) and timed DMA both match it; with the old
    // half-length prescalers instant DMA updated almost every vblank. Each
    // pair of runs starts from the same state: longer runs diverge into other
    // game situations.
    let start = system.save_state();
    let instant = page_flips(&mut system, 150);
    assert!((50..=58).contains(&instant), "{instant} instant-DMA flips");
    system.load_state(&start).unwrap();
    system.set_dma_timing(true);
    let timed = page_flips(&mut system, 150);
    assert!(
        (50..=58).contains(&timed),
        "{timed} timed-DMA flips in the first scene"
    );

    // Walk right, jumping, to a heavier scene with three enemies by the
    // "Tiger" graffiti. Lives (`02C1`) are frozen so the scripted play cannot
    // reach GAME OVER. The walk uses DMA timing, the desktop default.
    system.load_state(&start).unwrap();
    system.set_dma_timing(true);
    for k in 0..4400 {
        system.bus_mut().input_mut().buttons = if k % 10 < 8 {
            gc_core::button::RIGHT
        } else {
            0
        } | if k % 30 < 2 { gc_core::button::A } else { 0 };
        system.bus_mut().ram_mut()[0x2C1] = 3;
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    system.bus_mut().input_mut().buttons = gc_core::button::RIGHT;
    system.set_dma_timing(false);
    let busy = system.save_state();
    let instant = page_flips(&mut system, 300);
    assert!(
        (95..=112).contains(&instant),
        "{instant} instant-DMA flips in the busy scene"
    );
    system.load_state(&busy).unwrap();
    system.set_dma_timing(true);
    let timed = page_flips(&mut system, 300);
    assert!(
        (95..=112).contains(&timed),
        "{timed} timed-DMA flips in the busy scene"
    );
}

#[test]
fn enhanced_sound_rendering_changes_nothing_but_the_speaker_signal() {
    let Some(bios) = known_bios() else {
        return;
    };
    // The boot speech: direct-DAC streams, ramps and mode switches. Each run
    // drains either the raw mix or the speaker signal (they share a queue).
    let run = |options: gc_core::audio::RenderOptions, speaker: bool| {
        let mut system = System::new(bios.clone());
        system.audio_mut().set_render_options(options);
        system.audio_mut().set_capture(true);
        let mut out = Vec::new();
        for _ in 0..300 {
            system.run_frame();
            if speaker {
                out.extend(system.audio_mut().drain_speaker_frames().map(|[l, r]| l ^ r << 1));
            } else {
                out.extend(system.audio_mut().drain_samples().map(i32::from));
            }
        }
        (system.save_state(), crc32(&system.framebuffer()[..]), out)
    };
    let all = gc_core::audio::RenderOptions {
        band_limited: true,
        interpolate_samples: true,
        smooth_waves: true,
        stereo_width: 100,
    };
    let (state, frame, raw) = run(Default::default(), false);
    let (enhanced_state, enhanced_frame, enhanced_raw) = run(all, false);
    assert!(state == enhanced_state, "machine state differs");
    assert_eq!(frame, enhanced_frame);
    assert!(raw.iter().any(|&s| s != 0), "the boot speech is heard");
    assert_eq!(raw, enhanced_raw);
    let (.., plain) = run(Default::default(), true);
    let (.., enhanced) = run(all, true);
    assert_eq!(plain.len(), enhanced.len());
    assert_ne!(plain, enhanced, "the speaker signal is re-rendered");
}
