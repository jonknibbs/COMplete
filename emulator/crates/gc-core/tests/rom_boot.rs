use std::path::{Path, PathBuf};

use gc_core::bios::BiosError;
use gc_core::crc32::crc32;
use gc_core::{Bios, StopReason, System};
use gc_core::{regs, system::CPU_HZ};

fn rom_dir() -> PathBuf {
    std::env::var_os("GC_ROM_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(3)
                .expect("gc-core must remain in the emulator/crates workspace")
                .join("Roms")
        })
}

fn known_bios() -> Option<Bios> {
    let dir = rom_dir();
    if !dir.is_dir() {
        eprintln!(
            "skipping ROM integration test; ROM directory not found: {}",
            dir.display()
        );
        return None;
    }

    let bios = match Bios::find_in_dir(&dir) {
        Ok(bios) => bios,
        Err(BiosError::NotFound { .. }) => {
            eprintln!(
                "skipping ROM integration test; BIOS images are not present in {}",
                dir.display()
            );
            return None;
        }
        Err(error) => panic!("failed to load BIOS from {}: {error}", dir.display()),
    };
    let info = bios.info();
    assert!(
        info.internal_known(),
        "unexpected internal BIOS CRC32: {:08X}",
        info.internal_crc
    );
    assert!(
        info.kernel_known(),
        "unexpected external BIOS CRC32: {:08X}",
        info.kernel_crc
    );
    Some(bios)
}

#[test]
fn known_bios_reaches_the_main_menu() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::new(bios);
    for _ in 0..600 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    // Save mid-boot, then check that a restored copy reaches the same menu.
    let state = system.save_state();
    for _ in 0..600 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.frame, 1200);
    // Timer-paced menu animation phases and the BIOS time display follow the
    // fitted 5 MHz timer clock.
    assert_eq!(crc32(&system.framebuffer[..]), 0x5301_BD4E);

    let mut restored = System::new(known_bios().unwrap());
    restored.load_state(&state).unwrap();
    restored.set_graphics_tracing(true);
    for _ in 0..600 {
        assert_eq!(restored.run_frame(), StopReason::Done);
    }
    assert_eq!(restored.frame, 1200);
    assert_eq!(crc32(&restored.framebuffer[..]), 0x5301_BD4E);
    assert!(restored.save_state() == system.save_state());
    assert!(restored.bus.graphics_trace().unwrap().completed().is_some());
}

#[test]
fn graphics_tracing_preserves_known_bios_instruction_trace() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut plain = System::new(bios.clone());
    let mut traced = System::new(bios);
    plain.bus.write_watches.push((0, u16::MAX));
    traced.bus.write_watches.push((0, u16::MAX));
    traced.set_graphics_tracing(true);
    for step in 0..100_000 {
        assert_eq!(traced.step(), plain.step(), "step {step}");
        assert_eq!(traced.cpu.pc, plain.cpu.pc, "PC at step {step}");
        assert_eq!(
            traced.cpu.last_pc, plain.cpu.last_pc,
            "last PC at step {step}"
        );
        assert_eq!(
            traced.cpu.reg_ram, plain.cpu.reg_ram,
            "registers at step {step}"
        );
        assert_eq!(
            traced.cpu.iflags, plain.cpu.iflags,
            "interrupts at step {step}"
        );
        assert_eq!(traced.cycles, plain.cycles, "cycles at step {step}");
        assert_eq!(
            traced.bus.watch_hit.take(),
            plain.bus.watch_hit.take(),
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
    system.bus.write_watches = vec![(regs::SGDA, regs::SGDA), (regs::TM1D, regs::TM1D)];
    let mut first = None;
    let mut last = None;
    let mut samples = 0u64;
    let mut completed = false;
    while system.cycles < CPU_HZ * 6 {
        system.step();
        let Some(hit) = system.bus.watch_hit.take() else {
            continue;
        };
        if hit.addr == regs::SGDA && system.bus.reg(regs::SGC) & 0x8f == 0x88 {
            first.get_or_insert(system.cycles);
            last = Some(system.cycles);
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
    system.bus.audio.set_capture(true);
    let mut was_direct = false;
    let mut started = None;
    let mut stopped = None;
    let mut samples = Vec::new();
    while system.cycles < CPU_HZ * 5 {
        system.step();
        samples.extend(system.bus.audio.drain_speaker_samples());
        let direct = system.bus.reg(regs::SGC) & 0x8f == 0x88;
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
            eprintln!("skipping cartridge regression; missing {}", path.display());
            continue;
        }
        let mut system = System::new(bios.clone());
        system.insert_cart(0, gc_core::Cart::load(&path).unwrap());
        let mut entered_cart = false;
        while system.frame < 1800 {
            if (1200..1260).contains(&system.frame) {
                system.bus.input.set_stylus_pixel(30, 40);
            } else {
                system.bus.input.stylus = None;
            }
            assert_eq!(system.run_frame(), StopReason::Done);
            let pc = system.cpu.pc;
            if (0x2000..0xa000).contains(&pc)
                && system.bus.banks[((pc - 0x2000) >> 13) as usize].source
                    == gc_core::memory::BankSource::Cart(0)
            {
                entered_cart = true;
                break;
            }
        }
        assert!(entered_cart, "{filename} did not enter cartridge code");
    }
}

const LIGHTS_OUT: &str = "Lights Out (1997) (71-735).tgc";
/// Taps from `docs/lights-out-design.md`: select the game and solve puzzle 1.
const LIGHTS_OUT_TAPS: [(u64, u32, u32, u64); 6] = [
    (1200, 30, 40, 60),
    (1900, 100, 103, 60),
    (2501, 180, 151, 20),
    (2621, 18, 18, 25),
    (2696, 68, 18, 25),
    (2771, 118, 18, 25),
];

fn lights_out() -> Option<(Bios, gc_core::Cart)> {
    let bios = known_bios()?;
    let path = rom_dir().join(LIGHTS_OUT);
    if !path.exists() {
        eprintln!("skipping patch regression; missing {}", path.display());
        return None;
    }
    Some((bios, gc_core::Cart::load(&path).unwrap()))
}

/// Runs the scripted solve, returning the framebuffer CRC32 after each frame
/// in `record` (indexed from `record.start`).
fn run_lights_out(
    bios: &Bios,
    cart: gc_core::Cart,
    frames: u64,
    record: std::ops::Range<u64>,
) -> (System, Vec<u32>) {
    let mut system = System::new(bios.clone());
    system.insert_cart(0, cart);
    let mut crcs = Vec::new();
    while system.frame < frames {
        let f = system.frame;
        system.bus.input.stylus = None;
        if let Some(&(_, x, y, _)) = LIGHTS_OUT_TAPS
            .iter()
            .rev()
            .find(|&&(start, _, _, len)| f >= start && f - start < len)
        {
            system.bus.input.set_stylus_pixel(x, y);
        }
        assert_eq!(system.run_frame(), StopReason::Done);
        if record.contains(&system.frame) {
            crcs.push(crc32(&system.framebuffer[..]));
        }
    }
    (system, crcs)
}

/// Frames whose image changed both from the previous frame and to the next
/// one: the half-drawn board shown while the game redraws in place.
fn transient_frames(crcs: &[u32]) -> usize {
    crcs.windows(3)
        .filter(|w| w[0] != w[1] && w[1] != w[2] && w[0] != w[2])
        .count()
}

#[test]
fn lights_out_no_flicker_hides_half_drawn_boards_only() {
    let Some((bios, cart)) = lights_out() else {
        return;
    };
    let patch = gc_core::patches::find("lights-out/no-flicker").unwrap();
    let patched_cart = cart.with_patches(&[patch]).unwrap();
    assert_eq!(patched_cart.file_crc, cart.file_crc, "display-only patch");

    let window = 2600..3000;
    let (plain, plain_crcs) = run_lights_out(&bios, cart, 3000, window.clone());
    let (patched, patched_crcs) = run_lights_out(&bios, patched_cart, 3000, window);
    assert!(
        transient_frames(&plain_crcs) >= 10,
        "the unpatched redraw should show half-drawn boards"
    );
    assert_eq!(transient_frames(&patched_crcs), 0);

    // Every image shown with the patch is one the unpatched game also shows,
    // and the machine itself is unchanged.
    for crc in &patched_crcs {
        assert!(plain_crcs.contains(crc), "new image {crc:08X}");
    }
    assert_eq!(crc32(&patched.framebuffer[..]), 0x0E8F_075F);
    assert!(patched.save_state() == plain.save_state());
}

const BATMAN: &str = "Batman and Robin (1997) (71-709).tgc";

/// Boots Batman and Robin (optionally with the vblank-gate patch and with DMA
/// timing) and follows the documented route to gameplay: Cartridge icon, A
/// three times, Start.
fn batman_route(patched: bool, dma_timing: bool) -> Option<System> {
    let bios = known_bios()?;
    let path = rom_dir().join(BATMAN);
    if !path.exists() {
        eprintln!("skipping Batman regression; missing {}", path.display());
        return None;
    }
    let mut cart = gc_core::Cart::load(&path).unwrap();
    assert_eq!(cart.original_crc, 0xB336_E530);
    if patched {
        let patch = gc_core::patches::find("batman-and-robin/vblank-gate").unwrap();
        cart = cart.with_patches(&[patch]).unwrap();
        assert_eq!(cart.file_crc, 0x780F_0679);
    }
    let mut system = System::new(bios);
    system.insert_cart(0, cart);
    system.set_dma_timing(dma_timing);
    while system.frame < 3700 {
        let f = system.frame;
        system.bus.input.stylus = None;
        if (1200..1260).contains(&f) {
            system.bus.input.set_stylus_pixel(30, 40);
        } else if (3300..3360).contains(&f) {
            system.bus.input.set_stylus_pixel(82, 135);
        }
        system.bus.input.buttons = if [2100, 2800, 3000].iter().any(|&s| (s..s + 60).contains(&f)) {
            gc_core::button::A
        } else {
            0
        };
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    Some(system)
}

fn batman_gameplay(patched: bool) -> Option<System> {
    batman_route(patched, false)
}

#[test]
fn batman_hero_select_survives_timed_dma() {
    // With DMA timing, contention once also slowed interrupt handlers. The
    // hero-select PCM sound then starved the game tick, which re-entered on
    // the same register bank, walked through internal RAM and corrupted the
    // kernel key-queue pointer; the misread key code 0x88 powered off.
    let Some(mut system) = batman_route(false, true) else {
        return;
    };
    let lives = system.bus.ram[0x2C1];
    assert_eq!(lives, 3, "gameplay not reached");
    let mut page = system.bus.reg(regs::LCDC) & 0x40;
    let mut flipped = 0;
    for _ in 0..120 {
        assert_eq!(system.run_frame(), StopReason::Done);
        let now = system.bus.reg(regs::LCDC) & 0x40;
        flipped += usize::from(now != page);
        page = now;
        assert!(
            !(0x26C5..0x2720).contains(&system.cpu.pc),
            "BIOS power-off at {:04X}",
            system.cpu.pc
        );
    }
    assert!(flipped > 20, "only {flipped} game updates in gameplay");
}

/// Runs `frames` frames and counts the LCD page flips (game updates).
fn page_flips(system: &mut System, frames: usize) -> usize {
    let mut page = system.bus.reg(regs::LCDC) & 0x40;
    let mut flipped = 0;
    for _ in 0..frames {
        assert_eq!(system.run_frame(), StopReason::Done);
        let now = system.bus.reg(regs::LCDC) & 0x40;
        flipped += usize::from(now != page);
        page = now;
    }
    flipped
}

#[test]
fn batman_vblank_gate_locks_updates_to_vblank() {
    let Some(mut system) = batman_gameplay(true) else {
        return;
    };
    assert_eq!(crc32(&system.framebuffer[..]), 0x2321_3EE6);

    // With a 1.5x CPU, every vblank shows a new game update.
    system.set_overclock(150);
    let flipped = page_flips(&mut system, 120);
    assert!(flipped >= 119, "only {flipped} of 120 vblanks flipped");

    // Timed DMA needs a 2.5x CPU for the same.
    system.set_dma_timing(true);
    system.set_overclock(250);
    let flipped = page_flips(&mut system, 120);
    assert!(
        flipped >= 119,
        "only {flipped} of 120 timed-DMA vblanks flipped"
    );
}

#[test]
fn batman_matches_hardware_update_rate() {
    let Some(mut system) = batman_gameplay(false) else {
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
        system.bus.input.buttons = if k % 10 < 8 {
            gc_core::button::RIGHT
        } else {
            0
        } | if k % 30 < 2 { gc_core::button::A } else { 0 };
        system.bus.ram[0x2C1] = 3;
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    system.bus.input.buttons = gc_core::button::RIGHT;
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
fn batman_cheats_keep_health_and_lives() {
    let Some(mut system) = batman_gameplay(false) else {
        return;
    };
    const HEALTH: usize = 0x02C0;
    const LIVES: usize = 0x02C1;
    assert_eq!(system.bus.ram[LIVES], 3);
    let start = system.save_state();

    // Standing still beside the first enemy drains health and loses a life
    // (after about 1750 frames).
    for _ in 0..2000 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.bus.ram[LIVES], 2);

    system.load_state(&start).unwrap();
    let cheats = gc_core::cheats::resolve(&["batman-and-robin/no-damage".to_owned()]).unwrap();
    system.set_cheats(cheats).unwrap();
    for _ in 0..2500 {
        assert_eq!(system.run_frame(), StopReason::Done);
        assert_eq!(system.bus.ram[LIVES], 3);
    }
    assert_eq!(system.bus.ram[HEALTH], 0x14);

    // Infinite lives alone: health still drains and refills on each death.
    system.load_state(&start).unwrap();
    let cheats = gc_core::cheats::resolve(&["batman-and-robin/infinite-lives".to_owned()]).unwrap();
    system.set_cheats(cheats).unwrap();
    let mut health_lost = false;
    for _ in 0..2500 {
        assert_eq!(system.run_frame(), StopReason::Done);
        assert_eq!(system.bus.ram[LIVES], 3);
        health_lost |= system.bus.ram[HEALTH] == 0;
    }
    assert!(health_lost, "Batman never lost a life to test against");
}

#[test]
fn lights_out_fast_title_patch_matches_documented_image() {
    let Some((bios, cart)) = lights_out() else {
        return;
    };
    let patch = gc_core::patches::find("lights-out/fast-title").unwrap();
    let patched = cart.with_patches(&[patch]).unwrap();
    assert_eq!(patched.original_crc, 0x496E_FA62);
    assert_eq!(patched.file_crc, 0xA4F0_D774);
    let (plain, _) = run_lights_out(&bios, cart, 1900, 0..0);
    let (system, _) = run_lights_out(&bios, patched, 1900, 0..0);
    assert_eq!(crc32(&plain.framebuffer[..]), 0xBF89_E09E);
    assert_eq!(crc32(&system.framebuffer[..]), 0xD686_8D79);
}
