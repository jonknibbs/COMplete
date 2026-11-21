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
    // Crystal-clocked timers change menu animation phases and the BIOS time
    // display compared with the former, twice-as-slow timer implementation.
    assert_eq!(crc32(&system.framebuffer[..]), 0xEB1F_2E82);

    let mut restored = System::new(known_bios().unwrap());
    restored.load_state(&state).unwrap();
    restored.set_graphics_tracing(true);
    for _ in 0..600 {
        assert_eq!(restored.run_frame(), StopReason::Done);
    }
    assert_eq!(restored.frame, 1200);
    assert_eq!(crc32(&restored.framebuffer[..]), 0xEB1F_2E82);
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
fn boot_speech_dac_pacing_uses_the_crystal_clock() {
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
    // Measured regression bounds, not a claim of hardware-perfect speech.
    assert!(
        (3.5..3.8).contains(&duration),
        "boot speech duration: {duration:.6}s"
    );
    assert!(
        samples as f64 / duration > 6000.0,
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
