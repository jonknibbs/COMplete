use std::path::PathBuf;

use gc_core::bios::BiosError;
use gc_core::crc32::crc32;
use gc_core::{Bios, Cart, StopReason, System, button};
use gc_core::{regs, system::CPU_HZ};

fn rom_dir() -> PathBuf {
    gc_core::bios::default_rom_dir().unwrap_or_else(|| PathBuf::from("Roms"))
}

/// The BIOS colour scene the presented frame shows, if any.
fn bios_scene(system: &System) -> Option<gc_enhance::bios_colour::BiosColourScene> {
    gc_enhance::bios_colour::bios_colour_scene_for_owner(
        system.framebuffer(),
        system.bus().bios().info(),
        system.frame_owner(),
    )
}

fn known_bios() -> Option<Bios> {
    // Colour assertions need the enhancement registry (BIOS colour is always on).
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

fn rgba_pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
    let start = (y * gc_core::SCREEN_WIDTH + x) * 4;
    pixels[start..start + 4].try_into().unwrap()
}

#[test]
fn known_bios_reaches_the_main_menu() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::with_registry(bios, gc_enhance::REGISTRY);
    for _ in 0..300 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(
        bios_scene(&system),
        Some(gc_enhance::bios_colour::BiosColourScene::StartupLogo)
    );
    let logo_state = system.save_state();
    let logo_rgba = system.framebuffer_rgba_with_bios_colour(true);
    assert_eq!(rgba_pixel(&logo_rgba, 50, 60), [94, 174, 210, 255]);
    assert_ne!(logo_rgba, system.framebuffer_rgba());
    assert_eq!(system.save_state(), logo_state);
    for _ in 300..450 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    // The white flash between the logo and the menu takes the default theme.
    assert_eq!(
        system.frame_owner(),
        gc_core::presentation::FrameOwner::Bios
    );
    assert_eq!(
        bios_scene(&system),
        Some(gc_enhance::bios_colour::BiosColourScene::BiosUi)
    );
    let flash_rgba = system.framebuffer_rgba_with_bios_colour(true);
    assert_eq!(rgba_pixel(&flash_rgba, 100, 80), [0xEE, 0xF0, 0xEA, 255]);
    assert_ne!(flash_rgba, system.framebuffer_rgba());
    for _ in 450..600 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    // Save mid-boot, then check that a restored copy reaches the same menu.
    let state = system.save_state();
    for _ in 600..1200 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.frame(), 1200);
    assert_eq!(
        bios_scene(&system),
        Some(gc_enhance::bios_colour::BiosColourScene::MainMenu)
    );
    let menu_rgba = system.framebuffer_rgba_with_bios_colour(true);
    assert_eq!(rgba_pixel(&menu_rgba, 90, 35), [99, 168, 160, 255]);
    assert_eq!(rgba_pixel(&menu_rgba, 160, 30), [68, 40, 20, 255]);
    assert_ne!(menu_rgba, system.framebuffer_rgba());
    // Timer-paced menu animation phases and the BIOS time display follow the
    // fitted 5 MHz timer clock.
    assert_eq!(crc32(&system.framebuffer()[..]), 0x5301_BD4E);

    let mut restored = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
    restored.load_state(&state).unwrap();
    restored.set_graphics_tracing(true);
    for _ in 0..600 {
        assert_eq!(restored.run_frame(), StopReason::Done);
    }
    assert_eq!(restored.frame(), 1200);
    assert_eq!(
        bios_scene(&restored),
        Some(gc_enhance::bios_colour::BiosColourScene::MainMenu)
    );
    assert_eq!(crc32(&restored.framebuffer()[..]), 0x5301_BD4E);
    assert!(restored.save_state() == system.save_state());
    assert!(
        restored
            .bus()
            .graphics_trace()
            .unwrap()
            .completed()
            .is_some()
    );
}

#[test]
fn disabling_bios_auto_power_off_keeps_the_console_awake() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::with_registry(bios, gc_enhance::REGISTRY);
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

/// Holds each `(start, x, y)` tap for 30 frames while running until `until`.
fn run_bios_tap(system: &mut System, taps: &[(u64, u32, u32)], until: u64) {
    while system.frame() < until {
        let f = system.frame();
        system.bus_mut().input_mut().stylus = None;
        if let Some(&(_, x, y)) = taps
            .iter()
            .find(|&&(start, _, _)| (start..start + 30).contains(&f))
        {
            system.bus_mut().input_mut().set_stylus_pixel(x, y);
        }
        assert_eq!(system.run_frame(), StopReason::Done);
    }
}

#[test]
fn sonic_jam_spin_dash_hooks_launch_once_and_preserve_momentum() {
    let Some(bios) = known_bios() else {
        return;
    };
    let cart = Cart::load(&rom_dir().join("Sonic Jam (1998) (71-734).tgc")).unwrap();
    for patch_ids in [
        vec![],
        vec!["sonic-jam/physics"],
        vec!["sonic-jam/high-refresh-movement"],
        vec!["sonic-jam/physics", "sonic-jam/high-refresh-movement"],
    ] {
        for dma in [false, true] {
            for left in [false, true] {
                let patches: Vec<_> = patch_ids
                    .iter()
                    .map(|id| gc_enhance::patches::find(id).unwrap())
                    .collect();
                let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
                system.insert_cart(0, cart.with_patches(&patches).unwrap());
                system.set_dma_timing(dma);
                system.poke(regs::SYS, 0x40);
                {
                    let (cpu, bus) = system.parts_mut();
                    cpu.write_word(bus, regs::SPH, 0x03F4);
                }
                system.poke(regs::P3, 0x40);
                system.poke(regs::MMU3, 0x29);
                system.poke(regs::MMU4, 0x27);
                system.bus_mut().ram_mut()[0xDF] = 0x02;
                // The original crouched direction-change path enters spin,
                // then copies motion direction into facing before launching.
                system.bus_mut().ram_mut()[0xEC] = if left { 0x14 } else { 0 };
                system.bus_mut().ram_mut()[0xEA] = if left { 0x08 } else { 0x04 };
                system.bus_mut().ram_mut()[0xEB] = system.bus_mut().ram_mut()[0xEA];
                system.cpu_mut().pc = 0x6CE9;
                run_until_pc(&mut system, 0x6D3E);
                system.cpu_mut().pc = 0x676A;
                run_until_pc(&mut system, 0x67F6);
                assert_eq!(system.bus().ram()[0xDF], 0x0B);
                assert_eq!(system.cpu().r(5), 0x81, "spin sound setup changed");
                let patched = !patch_ids.is_empty();
                if patched {
                    assert_eq!(system.bus().ram()[0xE1] & 0x1F, 30);
                    assert_eq!(system.bus().ram()[0xE1] & 0x80 != 0, left);
                }

                let mut travel = 0;
                let mut substep_travel: i32 = 0;
                let high_refresh = patch_ids.contains(&"sonic-jam/high-refresh-movement");
                system.bus_mut().ram_mut()[0xEA] = 0;
                for animation_step in 0..4 {
                    system.bus_mut().ram_mut()[0xE7] = animation_step;
                    system.cpu_mut().pc = 0x676A;
                    run_until_pc(&mut system, 0x6847);
                    let speed = system.bus().ram()[0xE1] & 0x1F;
                    if patched {
                        assert!(
                            (28..=30).contains(&speed),
                            "{patch_ids:?}, dma={dma}, left={left}: spin lost momentum: {speed}"
                        );
                        assert_eq!(system.bus().ram()[0xE1] & 0x80 != 0, left);
                    } else {
                        assert_eq!(speed, 3 - animation_step);
                    }
                    travel += u32::from(speed);
                    if high_refresh {
                        system.poke(regs::MMU3, 0x23);
                        system.cpu_mut().pc = 0x64FE;
                        system.step();
                        assert_eq!(system.cpu().pc, 0x650B, "roll was not substepped");
                        system.cpu_mut().pc = 0x651A;
                        system.poke(1, if left { (-(speed as i8)) as u8 } else { speed });
                        system.step();
                        substep_travel += i32::from(system.cpu().r(1) as i8);
                        system.poke(regs::MMU3, 0x29);
                    }
                }
                assert!(
                    if patched { travel >= 115 } else { travel == 6 },
                    "{patch_ids:?}: unexpected spin travel {travel}"
                );
                if high_refresh {
                    assert!((22..=24).contains(&substep_travel.abs()));
                    assert_eq!(substep_travel < 0, left);
                }

                if patched {
                    let state = system.save_state();
                    system.load_state(&state).unwrap();
                    assert_eq!(system.save_state(), state);
                    system.bus_mut().ram_mut()[0xDF] = 0;
                    system.cpu_mut().pc = 0x6CE9;
                    run_until_pc(&mut system, 0x6D3E);
                    system.cpu_mut().pc = 0x676A;
                    run_until_pc(&mut system, 0x6847);
                    assert!(
                        system.bus().ram()[0xE1] & 0x1F > 15,
                        "leaving the spin animation discarded the boost"
                    );
                }
            }
        }
    }
}

/// `$EE` bit 5 sends the airborne code through `29:69DA: dec $E4` before the
/// gravity hook at `69DC`. The patch must keep owning its jump there; when it
/// let the `dec` run, the changed `$E4` read as a game-written speed, the arc
/// was dropped and a held jump only reached tap height.
#[test]
fn sonic_jam_physics_keeps_the_jump_on_ee_bit5_tiles() {
    let Some(bios) = known_bios() else {
        return;
    };
    let cart = Cart::load(&rom_dir().join("Sonic Jam (1998) (71-734).tgc")).unwrap();
    for patch_id in ["sonic-jam/physics", "sonic-jam/high-refresh-movement"] {
        let patch = gc_enhance::patches::find(patch_id).unwrap();
        let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
        system.insert_cart(0, cart.with_patches(&[patch]).unwrap());
        system.poke(regs::SYS, 0x40);
        system.poke(regs::P3, 0x40);
        system.poke(regs::MMU3, 0x29);
        system.poke(regs::MMU4, 0x27);
        system.bus_mut().ram_mut()[0xDF] = 0x07;
        system.bus_mut().ram_mut()[0xEA] = 0x80;
        system.bus_mut().ram_mut()[0xEE] = 0x20;
        system.cpu_mut().pc = 0x68A0;
        run_until_pc(&mut system, 0x68A3);
        let launch = system.bus().ram()[0xE4];
        assert!(launch < 0x0E, "{patch_id}: patch did not launch: E4={launch:02X}");

        // Jump released mid-rise on a bit-5 tile: one airborne gravity pass.
        system.bus_mut().ram_mut()[0xDF] = 0x08;
        system.bus_mut().ram_mut()[0xEA] = 0;
        {
            let (cpu, bus) = system.parts_mut();
            cpu.write_word(bus, regs::SPH, 0x03F4);
            cpu.write_word(bus, 0x03F4, 0x6000);
        }
        system.cpu_mut().pc = 0x69D2;
        run_until_pc(&mut system, 0x6000);
        let after = system.bus().ram()[0xE4];
        assert!(
            // Capped by the patch: about 16. The game's own `dec; add #8`: 12.
            after >= 0x14,
            "{patch_id}: arc was handed back to the game (release cap not applied): \
             E4 {launch:02X} -> {after:02X}"
        );
    }
}

fn run_until_pc(system: &mut System, target: u16) {
    for _ in 0..1000 {
        if system.cpu().pc == target {
            return;
        }
        let info = system.step();
        assert!(info.unknown_opcode.is_none(), "{info:?}");
    }
    panic!("did not reach {target:04X}; PC={:04X}", system.cpu().pc);
}

#[test]
fn sonic_jam_physics_prototype_paces_and_updates_gameplay() {
    let Some(bios) = known_bios() else {
        return;
    };
    let cart_path = rom_dir().join("Sonic Jam (1998) (71-734).tgc");
    let cart = match Cart::load(&cart_path) {
        Ok(cart) => cart,
        Err(error) => panic!("failed to load {}: {error}", cart_path.display()),
    };
    assert_eq!(cart.original_crc, 0x8B4A_63F9);
    let patch = gc_enhance::patches::find("sonic-jam/physics").unwrap();
    let patched_cart = cart.with_patches(&[patch]).unwrap();
    let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    system.insert_cart(0, cart);

    while system.frame() < 3100 {
        let frame = system.frame();
        system.bus_mut().input_mut().buttons = if [2150..2160, 2450..2460, 2650..2660]
            .iter()
            .any(|range| range.contains(&frame))
        {
            button::A
        } else {
            0
        };
        if (1200..1260).contains(&frame) {
            system.bus_mut().input_mut().set_stylus_pixel(30, 40);
        } else {
            system.bus_mut().input_mut().stylus = None;
        }
        assert_eq!(system.run_frame(), StopReason::Done);
    }

    assert_eq!(
        system.frame_owner(),
        gc_core::presentation::FrameOwner::Cartridge
    );
    let baseline_state = system.save_state();
    system.insert_cart(0, patched_cart.clone());
    system.load_state(&baseline_state).unwrap();
    system.set_overclock(200);
    let start_x = u16::from_be_bytes([system.bus().ram()[0xFC], system.bus().ram()[0xFD]]);
    system.bus_mut().input_mut().buttons = button::RIGHT;
    let mut page = system.bus().ram()[0x94];
    let mut flips = Vec::new();
    let mut speeds = Vec::new();
    for _ in 0..120 {
        assert_eq!(system.run_frame(), StopReason::Done);
        let next_page = system.bus().ram()[0x94];
        if next_page != page {
            page = next_page;
            flips.push(system.frame());
            speeds.push(system.bus().ram()[0xE1]);
        }
    }
    assert!(flips.len() >= 5, "expected gameplay page flips: {flips:?}");
    for pair in flips.windows(2) {
        assert!(
            pair[1] - pair[0] >= 5,
            "page flips were closer than five vblanks: {flips:?}"
        );
    }

    let running_x = u16::from_be_bytes([system.bus().ram()[0xFC], system.bus().ram()[0xFD]]);
    assert!(running_x > start_x, "Right did not move Sonic");
    assert!(
        system.bus().ram()[0xE1] & 0x1F >= 3,
        "ground acceleration did not raise speed: E1={:02X}, DF={:02X}, EC={:02X}, EB={:02X}, PC={:04X}, last PC={:04X}, speeds={speeds:?}",
        system.bus().ram()[0xE1],
        system.bus().ram()[0xDF],
        system.bus().ram()[0xEC],
        system.bus().ram()[0xEB],
        system.cpu().pc,
        system.cpu().last_pc
    );

    let start_y = u16::from_be_bytes([system.bus().ram()[0xFE], system.bus().ram()[0xFF]]);
    system.bus_mut().input_mut().buttons = button::RIGHT | button::A;
    for _ in 0..20 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_ne!(
        system.bus().ram()[0xEC] & 0x08,
        0,
        "jump input did not enter the airborne state"
    );
    let air_start_x = u16::from_be_bytes([system.bus().ram()[0xFC], system.bus().ram()[0xFD]]);
    let air_start_speed = system.bus().ram()[0xE1] & 0x1F;
    system.bus_mut().input_mut().buttons = button::A;
    for _ in 0..20 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    let jumped_y = u16::from_be_bytes([system.bus().ram()[0xFE], system.bus().ram()[0xFF]]);
    let jump_delta = jumped_y.wrapping_sub(start_y) as i16;
    assert!(
        (-100..=-10).contains(&jump_delta),
        "jump did not produce the expected upward displacement: {jump_delta}"
    );
    let air_end_x = u16::from_be_bytes([system.bus().ram()[0xFC], system.bus().ram()[0xFD]]);
    let air_end_speed = system.bus().ram()[0xE1] & 0x1F;
    assert!(
        air_end_x > air_start_x,
        "air momentum was lost after releasing Right: {air_start_x} -> {air_end_x}"
    );
    assert!(
        air_end_speed + 2 >= air_start_speed,
        "air speed dropped after releasing Right: {air_start_speed} -> {air_end_speed}"
    );

    system.bus_mut().input_mut().buttons = 0;
    for _ in 0..240 {
        assert_eq!(system.run_frame(), StopReason::Done);
        if system.bus().ram()[0xEC] & 0x08 == 0 {
            break;
        }
    }
    assert_eq!(
        system.bus().ram()[0xEC] & 0x08,
        0,
        "Sonic did not land within 240 vblanks"
    );
    let landed_y = u16::from_be_bytes([system.bus().ram()[0xFE], system.bus().ram()[0xFF]]);
    let landing_delta = landed_y.wrapping_sub(start_y) as i16;
    assert!(
        (-8..=8).contains(&landing_delta),
        "landing did not return to the original floor: delta={landing_delta}"
    );
    for _ in 0..10 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }

    system.set_overclock(100);
    let state = system.save_state();
    let mut restored = System::with_registry(bios, gc_enhance::REGISTRY);
    restored.insert_cart(0, patched_cart);
    restored.load_state(&state).unwrap();
    assert_eq!(restored.save_state(), state);
    for _ in 0..20 {
        assert_eq!(system.run_frame(), restored.run_frame());
        assert_eq!(system.bus().ram()[0xE1], restored.bus().ram()[0xE1]);
        assert_eq!(system.bus().ram()[0xE4], restored.bus().ram()[0xE4]);
        assert_eq!(system.framebuffer(), restored.framebuffer());
    }
    assert_eq!(system.save_state(), restored.save_state());
}

#[test]
fn bios_colour_covers_the_intro_and_every_application() {
    use gc_enhance::bios_colour::BiosColourScene as Scene;
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    while system.frame() < 460 {
        assert_eq!(system.run_frame(), StopReason::Done);
        assert_eq!(
            system.frame_owner(),
            gc_core::presentation::FrameOwner::Bios
        );
        let scene = bios_scene(&system);
        assert!(
            scene.is_some(),
            "intro frame {} is uncoloured",
            system.frame()
        );
        if [60, 150, 200].contains(&system.frame()) {
            assert_eq!(scene, Some(Scene::Intro), "frame {}", system.frame());
            assert_ne!(
                system.framebuffer_rgba_with_bios_colour(true),
                system.framebuffer_rgba()
            );
        }
    }

    for (icon, scene, exit) in [
        ((100, 40), Scene::PhoneBook, Some((15, 152))),
        ((165, 40), Scene::Calendar, None),
        ((30, 120), Scene::Calculator, Some((158, 71))),
        ((100, 120), Scene::HighScore, Some((15, 8))),
        ((165, 120), Scene::Solitaire, None),
    ] {
        let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
        run_bios_tap(&mut system, &[(600, icon.0, icon.1)], 800);
        assert_eq!(bios_scene(&system), Some(scene));
        let rgba = system.framebuffer_rgba_with_bios_colour(true);
        assert_ne!(rgba, system.framebuffer_rgba(), "{scene:?}");
        if let Some((x, y)) = exit {
            run_bios_tap(&mut system, &[(820, x, y)], 900);
            assert_eq!(bios_scene(&system), Some(scene));
            let rgba = system.framebuffer_rgba_with_bios_colour(true);
            assert_eq!(
                rgba_pixel(&rgba, 100, 60),
                [0xEE, 0xF0, 0xEA, 255],
                "{scene:?} Exit dialog takes the default theme"
            );
        }
    }

    let mut solitaire = System::with_registry(bios, gc_enhance::REGISTRY);
    run_bios_tap(
        &mut solitaire,
        &[(600, 165, 120), (720, 25, 50), (800, 25, 50)],
        870,
    );
    assert_eq!(bios_scene(&solitaire), Some(Scene::Solitaire));
    let rgba = solitaire.framebuffer_rgba_with_bios_colour(true);
    assert_eq!(rgba_pixel(&rgba, 2, 150), [0x2E, 0x7D, 0x4A, 255], "felt");
}

#[test]
fn bios_colour_stops_at_cartridge_launch() {
    use gc_core::presentation::FrameOwner;
    use gc_enhance::bios_colour::BiosColourScene as Scene;
    let Some((bios, cart)) = lights_out() else {
        return;
    };
    let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    system.insert_cart(0, cart.clone());
    let mut launch = None;
    let mut loading_state = None;
    while system.frame() < 1000 {
        let f = system.frame();
        if (600..660).contains(&f) {
            system.bus_mut().input_mut().set_stylus_pixel(30, 40);
        } else {
            system.bus_mut().input_mut().stylus = None;
        }
        assert_eq!(system.run_frame(), StopReason::Done);
        let coloured = system.framebuffer_rgba_with_bios_colour(true);
        match (system.frame_owner(), launch) {
            (FrameOwner::Bios, None) => {
                assert!(bios_scene(&system).is_some(), "frame {}", system.frame());
                if system.frame() == 760 {
                    assert_eq!(bios_scene(&system), Some(Scene::BiosUi));
                    assert_ne!(coloured, system.framebuffer_rgba(), "loading animation");
                    loading_state = Some(system.save_state());
                }
            }
            (FrameOwner::Cartridge, None) => {
                assert!(
                    (900..=910).contains(&system.frame()),
                    "launch at {}",
                    system.frame()
                );
                launch = Some(system.frame());
            }
            (FrameOwner::Cartridge, Some(start)) => {
                assert_eq!(bios_scene(&system), None);
                if system.frame() == start + 3 {
                    assert_ne!(coloured, system.framebuffer_rgba(), "launch wipe carry-over");
                }
                if system.frame() > start + 70 {
                    assert_eq!(
                        coloured,
                        system.framebuffer_rgba(),
                        "frame {}",
                        system.frame()
                    );
                }
            }
            (owner, _) => panic!("frame {} owned by {owner:?}", system.frame()),
        }
    }

    let game_state = system.save_state();
    let mut restored = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    restored.insert_cart(0, cart.clone());
    restored.load_state(&loading_state.unwrap()).unwrap();
    assert_eq!(restored.frame_owner(), FrameOwner::Bios);
    assert_eq!(bios_scene(&restored), Some(Scene::BiosUi));
    restored.load_state(&game_state).unwrap();
    assert_eq!(restored.frame_owner(), FrameOwner::Cartridge);
    assert_eq!(
        restored.framebuffer_rgba_with_bios_colour(true),
        restored.framebuffer_rgba()
    );
    assert_eq!(restored.save_state(), game_state);

    // A version 5 state has no launch tracking or enhancement sections:
    // its frames stay uncoloured unless they show the exact menu or logo.
    // Tail since v6: launch/owner (2), then (v13) overclock and remainder
    // (4), (v14) empty undo log and blit shift flags (2), (v15) select lines
    // and latched input (7), then (v12, no sections) a zero count.
    let payload_end = game_state.len() - 4 - 2 - 4 - 2 - 7 - 1;
    let mut legacy = game_state[..payload_end].to_vec();
    legacy[8..12].copy_from_slice(&5u32.to_le_bytes());
    let payload_len = (payload_end - 16) as u32;
    legacy[12..16].copy_from_slice(&payload_len.to_le_bytes());
    let crc = crc32(&legacy);
    legacy.extend_from_slice(&crc.to_le_bytes());
    restored.load_state(&legacy).unwrap();
    assert_eq!(restored.frame_owner(), FrameOwner::Unknown);
    assert_eq!(
        restored.framebuffer_rgba_with_bios_colour(true),
        restored.framebuffer_rgba()
    );

    // A reset hands the screen back to the BIOS.
    system.reset();
    for _ in 0..30 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.frame_owner(), FrameOwner::Bios);
    assert!(bios_scene(&system).is_some());
}

#[test]
fn graphics_tracing_preserves_known_bios_instruction_trace() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut plain = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    let mut traced = System::with_registry(bios, gc_enhance::REGISTRY);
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
    let mut system = System::with_registry(bios, gc_enhance::REGISTRY);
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
    let mut system = System::with_registry(bios, gc_enhance::REGISTRY);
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
            eprintln!("skipping cartridge regression; missing {}", path.display());
            continue;
        }
        let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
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
    let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    system.insert_cart(0, cart);
    let mut crcs = Vec::new();
    while system.frame() < frames {
        let f = system.frame();
        system.bus_mut().input_mut().stylus = None;
        if let Some(&(_, x, y, _)) = LIGHTS_OUT_TAPS
            .iter()
            .rev()
            .find(|&&(start, _, _, len)| f >= start && f - start < len)
        {
            system.bus_mut().input_mut().set_stylus_pixel(x, y);
        }
        assert_eq!(system.run_frame(), StopReason::Done);
        if record.contains(&system.frame()) {
            crcs.push(crc32(&system.framebuffer()[..]));
        }
    }
    (system, crcs)
}

/// Idle frames after which the BIOS has powered off an untouched game.
const LIGHTS_OUT_IDLE_FRAMES: u64 = 12_000;

/// Lights Out on an active board with the stylus lifted and auto power-off at
/// its default, plus the board's framebuffer CRC32.
fn lights_out_idle_board() -> Option<(System, u32)> {
    let (bios, cart) = lights_out()?;
    let (mut system, _) = run_lights_out(&bios, cart, 2620, 0..0);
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

// Split from the test above so the two 12,000-frame idle runs go in parallel.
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
    while system.frame() < end {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.bus().reg(regs::LCDC) & 0x80, 0);
    assert!(
        system.framebuffer().iter().all(|&pen| pen == 0),
        "normal inactivity power-off should remain enabled by default"
    );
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
    let patch = gc_enhance::patches::find("lights-out/no-flicker").unwrap();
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
    assert_eq!(crc32(&patched.framebuffer()[..]), 0x0E8F_075F);
    assert!(patched.save_state() == plain.save_state());
}

const BATMAN: &str = "Batman and Robin (1997) (71-709).tgc";

/// Boots Batman and Robin (optionally with DMA timing) and follows the
/// documented route to gameplay: Cartridge icon, A three times, Start.
fn batman_route(dma_timing: bool) -> Option<System> {
    let bios = known_bios()?;
    let path = rom_dir().join(BATMAN);
    if !path.exists() {
        eprintln!("skipping Batman regression; missing {}", path.display());
        return None;
    }
    let cart = gc_core::Cart::load(&path).unwrap();
    assert_eq!(cart.original_crc, 0xB336_E530);
    let mut system = System::with_registry(bios, gc_enhance::REGISTRY);
    system.insert_cart(0, cart);
    system.set_dma_timing(dma_timing);
    while system.frame() < 3700 {
        let f = system.frame();
        system.bus_mut().input_mut().stylus = None;
        if (1200..1260).contains(&f) {
            system.bus_mut().input_mut().set_stylus_pixel(30, 40);
        } else if (3300..3360).contains(&f) {
            system.bus_mut().input_mut().set_stylus_pixel(82, 135);
        }
        system.bus_mut().input_mut().buttons =
            if [2100, 2800, 3000].iter().any(|&s| (s..s + 60).contains(&f)) {
                gc_core::button::A
            } else {
                0
            };
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    Some(system)
}

fn batman_gameplay() -> Option<System> {
    batman_route(false)
}

#[test]
fn batman_hero_select_survives_timed_dma() {
    // With DMA timing, contention once also slowed interrupt handlers. The
    // hero-select PCM sound then starved the game tick, which re-entered on
    // the same register bank, walked through internal RAM and corrupted the
    // kernel key-queue pointer; the misread key code 0x88 powered off.
    let Some(mut system) = batman_route(true) else {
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
fn batman_high_refresh_state_resumes_identically() {
    let Some(stock) = batman_route(true) else {
        return;
    };
    let start = stock.save_state();
    let cart = gc_core::Cart::load(&rom_dir().join(BATMAN)).unwrap();
    let patch = gc_enhance::patches::find("batman-and-robin/high-refresh").unwrap();
    let cart = cart.with_patches(&[patch]).unwrap();
    let fresh = || {
        let mut system = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
        system.insert_cart(0, cart.clone());
        system.set_dma_timing(true);
        system
    };
    let mut system = fresh();
    system.load_state(&start).unwrap();
    system.bus_mut().input_mut().buttons = gc_core::button::RIGHT;
    for _ in 0..60 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    // A vblank with no render in progress (the mid-render case is
    // `batman_high_refresh_state_saved_mid_render_replays`). The render flag
    // is byte 1 of the Batman section, after its tag and u32 length.
    let rendering = |state: &[u8]| {
        let tag = b"batman-and-robin";
        let at = state.windows(tag.len()).position(|w| w == tag).expect("Batman section");
        state[at + tag.len() + 4 + 1] != 0
    };
    let state = (0..120)
        .find_map(|_| {
            assert_eq!(system.run_frame(), StopReason::Done);
            let state = system.save_state();
            (!rendering(&state)).then_some(state)
        })
        .expect("a vblank with no render in progress");
    let mut restored = fresh();
    restored.load_state(&state).unwrap();
    assert!(restored.save_state() == state, "save after load must round-trip");
    for _ in 0..60 {
        assert_eq!(system.run_frame(), restored.run_frame());
    }
    assert!(
        system.save_state() == restored.save_state(),
        "the loaded run diverged from the uninterrupted one"
    );
}

/// Steps until a draw-only render (an enhancement recording writes to undo)
/// has run 300 steps.
fn step_into_draw_only(system: &mut System) {
    let mut recorded = 0;
    for _ in 0..2_000_000 {
        system.step();
        recorded = if system.bus().undo_recording() { recorded + 1 } else { 0 };
        if recorded == 300 {
            return;
        }
    }
    panic!("no draw-only render ran 300 steps");
}

/// Mid draw-only render, changes the carts or loads a state on several
/// machines; each must finish the render as the patched `system` does,
/// leaving the same RAM and VRAM. All run at the patch's own speed, so
/// detaching does not change the timing. The machines:
/// - toggled: the patch is switched off (`plain` inserted);
/// - kept: the same patched cart is inserted again;
/// - bounced: switched off and straight back on (the finishing instance
///   carries on);
/// - loaded: the state loaded without the patch;
/// - chained: that machine's state, saved at once and loaded with the patch;
/// - reloaded / reloaded-on: a state saved just after switching it off,
///   loaded without and with the patch.
fn assert_patch_off_mid_render_finishes_it(
    system: &mut System,
    fresh: &dyn Fn() -> System,
    patched: &Cart,
    plain: &Cart,
) {
    step_into_draw_only(system);
    let overclock = system.overclock();
    let state = system.save_state();
    let without_patch = || {
        let mut machine = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
        machine.insert_cart(0, plain.clone());
        machine.set_dma_timing(system.dma_timing());
        machine.set_overclock(overclock);
        machine
    };
    let mut toggled = fresh();
    toggled.load_state(&state).unwrap();
    toggled.set_overclock(overclock);
    toggled.insert_cart(0, plain.clone());
    assert!(toggled.patch_overclock().is_none(), "the patch is still on");
    assert!(toggled.bus().undo_recording(), "switching off dropped the render");
    let retiring_state = toggled.save_state();
    let mut kept = fresh();
    kept.load_state(&state).unwrap();
    kept.insert_cart(0, patched.clone());
    assert!(kept.bus().undo_recording(), "re-inserting the cart dropped the render");
    let mut bounced = fresh();
    bounced.load_state(&state).unwrap();
    // Held at the patch's speed: a speed change in between clears the
    // sub-cycle remainder.
    bounced.set_overclock(overclock);
    bounced.insert_cart(0, plain.clone());
    bounced.insert_cart(0, patched.clone());
    assert!(bounced.bus().undo_recording(), "switching back on dropped the render");
    // Same instances, same state: nothing built afresh, nothing retiring.
    assert!(kept.save_state() == state, "kept: enhancement state changed");
    assert!(bounced.save_state() == state, "bounced: enhancement state changed");
    let mut loaded = without_patch();
    loaded.load_state(&state).unwrap();
    assert!(loaded.bus().undo_recording(), "the load did not resume the render");
    let mut chained = fresh();
    chained.load_state(&loaded.save_state()).unwrap();
    assert!(chained.bus().undo_recording(), "chained: the patched load lost the render");
    let mut reloaded = without_patch();
    reloaded.load_state(&retiring_state).unwrap();
    assert!(reloaded.bus().undo_recording(), "the retiring section was not resumed");
    let mut reloaded_on = fresh();
    reloaded_on.load_state(&retiring_state).unwrap();
    assert!(reloaded_on.bus().undo_recording(), "the active instance did not resume it");
    let mut others = [
        ("toggled", toggled),
        ("kept", kept),
        ("bounced", bounced),
        ("loaded", loaded),
        ("chained", chained),
        ("reloaded", reloaded),
        ("reloaded-on", reloaded_on),
    ];
    for _ in 0..2_000_000 {
        system.step();
        for (_, other) in &mut others {
            other.step();
        }
        if !system.bus().undo_recording() {
            break;
        }
    }
    assert!(!system.bus().undo_recording(), "the render never finished");
    for (label, other) in &others {
        assert!(!other.bus().undo_recording(), "{label}: render still recording");
        assert_eq!(other.cycles(), system.cycles(), "{label}: timing differs");
        assert!(other.bus().ram()[..] == system.bus().ram()[..], "{label}: RAM differs");
        assert!(other.bus().ext_ram()[..] == system.bus().ext_ram()[..], "{label}: ext RAM differs");
        assert!(other.bus().vram()[..] == system.bus().vram()[..], "{label}: VRAM differs");
    }
}

/// Steps `system` into a draw-only render (an enhancement recording writes
/// to undo), some way into it, then checks that a state saved there and loaded
/// into `fresh()` runs on identically to the uninterrupted machine.
fn assert_mid_draw_only_state_replays(system: &mut System, fresh: &dyn Fn() -> System) {
    step_into_draw_only(system);
    let state = system.save_state();
    let mut restored = fresh();
    restored.load_state(&state).unwrap();
    assert!(restored.bus().undo_recording(), "the undo log was not restored");
    assert!(restored.save_state() == state, "save after load must round-trip");
    for _ in 0..60 {
        assert_eq!(system.run_frame(), restored.run_frame());
    }
    assert!(
        system.save_state() == restored.save_state(),
        "the run loaded mid render diverged from the uninterrupted one"
    );
}

#[test]
fn batman_high_refresh_state_saved_mid_render_replays() {
    let Some(stock) = batman_route(true) else {
        return;
    };
    let cart = gc_core::Cart::load(&rom_dir().join(BATMAN)).unwrap();
    let patch = gc_enhance::patches::find("batman-and-robin/high-refresh").unwrap();
    let cart = cart.with_patches(&[patch]).unwrap();
    let fresh = || {
        let mut system = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
        system.insert_cart(0, cart.clone());
        system.set_dma_timing(true);
        system
    };
    let mut system = fresh();
    system.load_state(&stock.save_state()).unwrap();
    system.bus_mut().input_mut().buttons = gc_core::button::RIGHT;
    for _ in 0..30 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    let walking = system.save_state();
    assert_mid_draw_only_state_replays(&mut system, &fresh);
    let mut system = fresh();
    system.load_state(&walking).unwrap();
    let plain = gc_core::Cart::load(&rom_dir().join(BATMAN)).unwrap();
    assert_patch_off_mid_render_finishes_it(&mut system, &fresh, &cart, &plain);
}

#[test]
fn sonic_high_refresh_state_saved_mid_render_replays() {
    let Some(bios) = known_bios() else {
        return;
    };
    let cart = Cart::load(&rom_dir().join("Sonic Jam (1998) (71-734).tgc")).unwrap();
    // The route of `sonic_jam_physics_prototype_paces_and_updates_gameplay`.
    let mut stock = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    stock.insert_cart(0, cart.clone());
    while stock.frame() < 3100 {
        let frame = stock.frame();
        stock.bus_mut().input_mut().buttons = if [2150..2160, 2450..2460, 2650..2660]
            .iter()
            .any(|range| range.contains(&frame))
        {
            button::A
        } else {
            0
        };
        if (1200..1260).contains(&frame) {
            stock.bus_mut().input_mut().set_stylus_pixel(30, 40);
        } else {
            stock.bus_mut().input_mut().stylus = None;
        }
        assert_eq!(stock.run_frame(), StopReason::Done);
    }
    let patch = gc_enhance::patches::find("sonic-jam/high-refresh-movement").unwrap();
    let cart = cart.with_patches(&[patch]).unwrap();
    let fresh = || {
        let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
        system.insert_cart(0, cart.clone());
        system
    };
    let mut system = fresh();
    system.load_state(&stock.save_state()).unwrap();
    system.bus_mut().input_mut().buttons = button::RIGHT;
    for _ in 0..30 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    let running = system.save_state();
    assert_mid_draw_only_state_replays(&mut system, &fresh);
    let mut system = fresh();
    system.load_state(&running).unwrap();
    let plain = Cart::load(&rom_dir().join("Sonic Jam (1998) (71-734).tgc")).unwrap();
    assert_patch_off_mid_render_finishes_it(&mut system, &fresh, &cart, &plain);
}

#[test]
fn batman_high_refresh_keeps_game_speed() {
    let Some(stock) = batman_route(true) else {
        return;
    };
    let start = stock.save_state();
    let cart = gc_core::Cart::load(&rom_dir().join(BATMAN)).unwrap();
    let patch = gc_enhance::patches::find("batman-and-robin/high-refresh").unwrap();
    // (game updates, Batman X, page flips, distinct frames) over 120 vblanks
    // walking right from the same state.
    let run = |patched: bool| {
        let mut system = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
        let patches = if patched { vec![patch] } else { vec![] };
        system.insert_cart(0, cart.with_patches(&patches).unwrap());
        system.set_dma_timing(true);
        system.load_state(&start).unwrap();
        system.bus_mut().input_mut().buttons = gc_core::button::RIGHT;
        let (mut updates, mut flips, mut distinct) = (0, 0, 0);
        let mut counter = system.bus().ram()[0x288];
        let mut page = system.bus().reg(regs::LCDC) & 0x40;
        let mut frame = crc32(&system.framebuffer()[..]);
        for _ in 0..120 {
            assert_eq!(system.run_frame(), StopReason::Done);
            updates += usize::from(system.bus().ram()[0x288] != counter);
            counter = system.bus().ram()[0x288];
            let now = system.bus().reg(regs::LCDC) & 0x40;
            flips += usize::from(now != page);
            page = now;
            let crc = crc32(&system.framebuffer()[..]);
            distinct += usize::from(crc != frame);
            frame = crc;
        }
        let x = u16::from_be_bytes([system.bus().ram()[0x2B0], system.bus().ram()[0x2B1]]);
        (updates, x, flips, distinct)
    };
    let (stock_updates, stock_x, stock_flips, stock_distinct) = run(false);
    let (updates, x, flips, distinct) = run(true);
    assert_eq!(system_overclock_of(patch), 600);
    assert!(
        updates.abs_diff(stock_updates) <= 1,
        "updates {updates} vs stock {stock_updates}"
    );
    // The display lags one update (2 px); RAM may hold a drawn position.
    assert!(x.abs_diff(stock_x) <= 2, "X {x:04X} vs stock {stock_x:04X}");
    assert!(stock_flips < 50, "stock flipped {stock_flips} times");
    // Measured 111: a vblank that flips twice (an extra render just before
    // an update's) leaves the page bit where it was, though the picture is new.
    assert!(flips >= 105, "only {flips} of 120 vblanks flipped");
    assert!(
        distinct >= stock_distinct + 25,
        "{distinct} distinct frames vs stock {stock_distinct}"
    );
}

/// CPU speed an enabled patch's enhancement sets.
fn system_overclock_of(patch: &'static gc_core::patches::Patch) -> u32 {
    let mut system = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
    let cart = gc_core::Cart::load(&rom_dir().join(BATMAN)).unwrap();
    system.insert_cart(0, cart.with_patches(&[patch]).unwrap());
    system.overclock()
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
fn batman_cheats_keep_health_and_lives() {
    let Some(mut system) = batman_gameplay() else {
        return;
    };
    const HEALTH: usize = 0x02C0;
    const LIVES: usize = 0x02C1;
    assert_eq!(system.bus().ram()[LIVES], 3);
    let start = system.save_state();

    // Standing still beside the first enemy drains health and loses a life
    // (after about 1750 frames).
    for _ in 0..2000 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.bus().ram()[LIVES], 2);

    system.load_state(&start).unwrap();
    let cheats = gc_host::cheats::resolve(&["batman-and-robin/no-damage".to_owned()]).unwrap();
    system.set_cheats(cheats).unwrap();
    for _ in 0..2500 {
        assert_eq!(system.run_frame(), StopReason::Done);
        assert_eq!(system.bus().ram()[LIVES], 3);
    }
    assert_eq!(system.bus().ram()[HEALTH], 0x14);

    // Infinite lives alone: health still drains and refills on each death.
    system.load_state(&start).unwrap();
    let cheats = gc_host::cheats::resolve(&["batman-and-robin/infinite-lives".to_owned()]).unwrap();
    system.set_cheats(cheats).unwrap();
    let mut health_lost = false;
    for _ in 0..2500 {
        assert_eq!(system.run_frame(), StopReason::Done);
        assert_eq!(system.bus().ram()[LIVES], 3);
        health_lost |= system.bus().ram()[HEALTH] == 0;
    }
    assert!(health_lost, "Batman never lost a life to test against");
}

#[test]
fn lights_out_fast_title_patch_matches_documented_image() {
    let Some((bios, cart)) = lights_out() else {
        return;
    };
    let patch = gc_enhance::patches::find("lights-out/fast-title").unwrap();
    let patched = cart.with_patches(&[patch]).unwrap();
    assert_eq!(patched.original_crc, 0x496E_FA62);
    assert_eq!(patched.file_crc, 0xA4F0_D774);
    let (plain, _) = run_lights_out(&bios, cart, 1900, 0..0);
    let (system, _) = run_lights_out(&bios, patched, 1900, 0..0);
    assert_eq!(crc32(&plain.framebuffer()[..]), 0xBF89_E09E);
    assert_eq!(crc32(&system.framebuffer()[..]), 0xD686_8D79);
}
