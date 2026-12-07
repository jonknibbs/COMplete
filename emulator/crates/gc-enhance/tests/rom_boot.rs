//! ROM integration tests of the patches and enhancements (Sonic Jam physics
//! and high refresh, Batman and Williams high refresh, Lights Out patches,
//! BIOS colour).

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;

use gc_core::crc32::crc32;
use gc_core::{Cart, StopReason, System, button};
use gc_core::regs;
use roms::*;

/// The BIOS colour scene the presented frame shows, if any.
fn bios_scene(system: &System) -> Option<gc_enhance::bios_colour::BiosColourScene> {
    gc_enhance::bios_colour::bios_colour_scene_for_owner(
        system.framebuffer(),
        system.bus().bios().info(),
        system.frame_owner(),
    )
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
    let (plain, plain_crcs) = run_lights_out(gc_enhance::REGISTRY, &bios, cart, 3000, window.clone());
    let (patched, patched_crcs) = run_lights_out(gc_enhance::REGISTRY, &bios, patched_cart, 3000, window);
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

#[test]
fn batman_high_refresh_state_resumes_identically() {
    let Some(stock) = batman_route(gc_enhance::REGISTRY, true) else {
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
    let Some(stock) = batman_route(gc_enhance::REGISTRY, true) else {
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
    let Some(stock) = batman_route(gc_enhance::REGISTRY, true) else {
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
fn lights_out_fast_title_patch_matches_documented_image() {
    let Some((bios, cart)) = lights_out() else {
        return;
    };
    let patch = gc_enhance::patches::find("lights-out/fast-title").unwrap();
    let patched = cart.with_patches(&[patch]).unwrap();
    assert_eq!(patched.original_crc, 0x496E_FA62);
    assert_eq!(patched.file_crc, 0xA4F0_D774);
    let (plain, _) = run_lights_out(gc_enhance::REGISTRY, &bios, cart, 1900, 0..0);
    let (system, _) = run_lights_out(gc_enhance::REGISTRY, &bios, patched, 1900, 0..0);
    assert_eq!(crc32(&plain.framebuffer()[..]), 0xBF89_E09E);
    assert_eq!(crc32(&system.framebuffer()[..]), 0xD686_8D79);
}

const WILLIAMS: &str = "Williams Arcade Classics (1997) (71-722).tgc";

/// A Williams game booted at stock speed into its first moments of play,
/// with the inputs of its `williams-*-play` fixture (frames as `run`).
fn williams_route(
    until: u64,
    taps: &[(u64, u32, u32)],
    presses: &[(u64, u16)],
) -> Option<(System, Cart)> {
    let bios = known_bios()?;
    let path = rom_dir().join(WILLIAMS);
    if !path.exists() {
        eprintln!("skipping Williams test; missing {}", path.display());
        return None;
    }
    let cart = Cart::load(&path).unwrap();
    let mut system = System::with_registry(bios, gc_enhance::REGISTRY);
    system.insert_cart(0, cart.clone());
    while system.frame() < until {
        let frame = system.frame();
        let tap = [(1200, 30, 40, 60)]
            .into_iter()
            .chain(taps.iter().map(|&(at, x, y)| (at, x, y, 20)))
            .find(|&(at, _, _, len)| (at..at + len).contains(&frame));
        match tap {
            Some((_, x, y, _)) => system.bus_mut().input_mut().set_stylus_pixel(x, y),
            None => system.bus_mut().input_mut().stylus = None,
        }
        system.bus_mut().input_mut().buttons = presses
            .iter()
            .filter(|&&(at, _)| (at..at + 20).contains(&frame))
            .fold(0, |buttons, &(_, button)| buttons | button);
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    Some((system, cart))
}

/// Saves `system`'s state, loads it into `fresh()`, and checks that both run
/// on identically for 60 frames.
fn assert_state_replays(system: &mut System, fresh: &dyn Fn() -> System, label: &str) {
    let state = system.save_state();
    let mut restored = fresh();
    restored.load_state(&state).unwrap();
    assert!(restored.save_state() == state, "{label}: save after load must round-trip");
    for _ in 0..60 {
        assert_eq!(system.run_frame(), restored.run_frame());
    }
    assert!(
        system.save_state() == restored.save_state(),
        "{label}: the loaded run diverged from the uninterrupted one"
    );
}

/// BIOS page flip service, called by every Williams render (`call $4950`).
const FLIP_SERVICE: u16 = 0x4950;

/// Steps an extra render to the given phase: inside its page flip (the undo
/// log is off), or, with `after`, back recording after the flip.
fn step_into_extra_flip(system: &mut System, after: bool) {
    let mut recorded = 0;
    for _ in 0..4_000_000 {
        let was = system.bus().undo_recording();
        system.step();
        recorded = if system.bus().undo_recording() { recorded + 1 } else { 0 };
        // Recording stops at the flip call; the call has just run.
        if was && recorded == 0 && system.cpu().pc == FLIP_SERVICE {
            for _ in 0..5 {
                system.step();
            }
            assert!(!system.bus().undo_recording(), "the flip ended within 5 steps");
            if !after {
                return;
            }
            // The flip service is short: recording resumes as it returns.
            for _ in 0..200 {
                system.step();
                if system.bus().undo_recording() {
                    for _ in 0..20 {
                        system.step();
                    }
                    assert!(system.bus().undo_recording(), "the post-flip drawing ended at once");
                    return;
                }
            }
            panic!("recording did not resume as the flip returned");
        }
    }
    panic!("no extra render reached its page flip");
}

/// The patched machine for a Williams route, started from `stock`'s state
/// and run 30 frames with `buttons` held.
fn williams_patched(
    stock: &System,
    cart: &Cart,
    patch: &str,
    buttons: u16,
) -> (System, Cart, impl Fn() -> System) {
    let patch = gc_enhance::patches::find(patch).unwrap();
    let patched = cart.with_patches(&[patch]).unwrap();
    let fresh = {
        let patched = patched.clone();
        move || {
            let mut system = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
            system.insert_cart(0, patched.clone());
            system
        }
    };
    let mut system = fresh();
    system.load_state(&stock.save_state()).unwrap();
    system.bus_mut().input_mut().buttons = buttons;
    for _ in 0..30 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    (system, patched, fresh)
}

/// States saved in each phase of an extra render (drawing, inside the flip,
/// and with `after`, drawing after the flip) replay identically, and
/// switching the patch off mid-render finishes the render as the patch does.
fn assert_williams_mid_render_states_replay(
    stock: &System,
    cart: &Cart,
    patch: &str,
    buttons: u16,
    after: bool,
) {
    let (mut system, patched, fresh) = williams_patched(stock, cart, patch, buttons);
    let playing = system.save_state();
    assert_mid_draw_only_state_replays(&mut system, &fresh);
    for (phase_after, label) in [(false, "inside the flip"), (true, "after the flip")] {
        if phase_after && !after {
            continue;
        }
        let mut system = fresh();
        system.load_state(&playing).unwrap();
        step_into_extra_flip(&mut system, phase_after);
        assert_state_replays(&mut system, &fresh, label);
    }
    let mut system = fresh();
    system.load_state(&playing).unwrap();
    assert_patch_off_mid_render_finishes_it(&mut system, &fresh, &patched, cart);
}

#[test]
fn williams_defender_high_refresh_state_saved_mid_render_replays() {
    // williams-select + williams-defender-play.
    let Some((stock, cart)) = williams_route(
        3440,
        &[],
        &[(2350, button::LEFT), (2600, button::LEFT), (2900, button::A), (3250, button::A)],
    ) else {
        return;
    };
    // The render clears the back page after its flip: all three phases.
    let patch = "williams-arcade-classics/defender-high-refresh";
    assert_williams_mid_render_states_replay(&stock, &cart, patch, button::RIGHT, true);
}

#[test]
fn williams_joust_high_refresh_state_saved_mid_render_replays() {
    // williams-select + williams-joust-play.
    let Some((stock, cart)) = williams_route(2940, &[(2350, 25, 50)], &[(2700, button::A)]) else {
        return;
    };
    // The block draws the HUD after its flip: all three phases.
    let patch = "williams-arcade-classics/joust-high-refresh";
    assert_williams_mid_render_states_replay(&stock, &cart, patch, button::RIGHT, true);
}

fn sinistar_route() -> Option<(System, Cart)> {
    // williams-select + williams-sinistar-play.
    williams_route(3190, &[(2350, 170, 50)], &[(2700, button::A), (2990, button::A)])
}

#[test]
fn williams_sinistar_high_refresh_state_saved_mid_render_replays() {
    let Some((stock, cart)) = sinistar_route() else {
        return;
    };
    // The flip is the render's last call, so there is no post-flip phase.
    let patch = "williams-arcade-classics/sinistar-high-refresh";
    assert_williams_mid_render_states_replay(&stock, &cart, patch, button::RIGHT, false);
}

/// Sinistar's own render does not flip (an extra render straight after it is
/// shown instead): a state saved as that flip is skipped replays, and
/// switching the patch off there leaves a game that still flips pages.
#[test]
fn williams_sinistar_hidden_native_flip_state_replays() {
    let Some((stock, cart)) = sinistar_route() else {
        return;
    };
    let patch = "williams-arcade-classics/sinistar-high-refresh";
    let (mut system, _, fresh) = williams_patched(&stock, &cart, patch, button::RIGHT);
    // 84:6E0F `call $4950` in a native render (no undo log).
    let at_native_flip = |system: &System| {
        system.cpu().pc == 0x6E0F && !system.bus().undo_recording()
    };
    let mut found = false;
    for _ in 0..4_000_000 {
        system.step();
        if at_native_flip(&system) {
            found = true;
            break;
        }
    }
    assert!(found, "no native render reached its flip");
    let page = system.bus().ram()[0x94] & 1;
    let state = system.save_state();
    system.step();
    assert_ne!(system.cpu().pc, FLIP_SERVICE, "the native flip was not skipped");
    assert_eq!(system.bus().ram()[0x94] & 1, page, "the page flipped");
    let mut restored = fresh();
    restored.load_state(&state).unwrap();
    restored.step();
    assert_eq!(restored.cpu().pc, system.cpu().pc, "the restored run did not skip it");
    let mut system = fresh();
    system.load_state(&state).unwrap();
    assert_state_replays(&mut system, &fresh, "at the hidden flip");
    // Patch off right there: the game carries on flipping on its own.
    let mut off = fresh();
    off.load_state(&state).unwrap();
    off.insert_cart(0, cart.clone());
    assert!(off.patch_overclock().is_none(), "the patch is still on");
    let mut flips = 0;
    let mut page = off.bus().ram()[0x94] & 1;
    for _ in 0..120 {
        assert_eq!(off.run_frame(), StopReason::Done);
        let now = off.bus().ram()[0x94] & 1;
        flips += usize::from(now != page);
        page = now;
    }
    // Stock flips about 20 times a second.
    assert!(flips >= 30, "only {flips} flips in 120 vblanks with the patch off");
}

fn robotron_route() -> Option<(System, Cart)> {
    // williams-select + williams-robotron-play.
    williams_route(
        3590,
        &[],
        &[(2350, button::RIGHT), (2600, button::RIGHT), (2900, button::A), (3250, button::A)],
    )
}

const ROBOTRON_PATCH: &str = "williams-arcade-classics/robotron-high-refresh";

/// Robotron walking up: a state saved mid extra render replays, and switching
/// the patch off there finishes the render as the patch does.
#[test]
fn williams_robotron_high_refresh_state_saved_mid_render_replays() {
    let Some((stock, cart)) = robotron_route() else {
        return;
    };
    let (mut system, patched, fresh) = williams_patched(&stock, &cart, ROBOTRON_PATCH, button::UP);
    let walking = system.save_state();
    assert_mid_draw_only_state_replays(&mut system, &fresh);
    let mut system = fresh();
    system.load_state(&walking).unwrap();
    assert_patch_off_mid_render_finishes_it(&mut system, &fresh, &patched, &cart);
}

/// Steps into a sprite draw (85:47FA, called from 717F) with its position
/// moved off the 8 px grid, in an extra render (`extra`) or in the game's own.
fn step_into_moved_draw(system: &mut System, extra: bool) {
    for _ in 0..4_000_000 {
        system.step();
        let cpu = system.cpu();
        if cpu.pc != 0x47FA || system.bus().undo_recording() != extra {
            continue;
        }
        let ram = system.bus().ram();
        let sp = usize::from(cpu.sp);
        let sprite = ram[sp..sp + 2] == [0x71, 0x88];
        let base = usize::from(cpu.ps0 & 0xF8);
        let (x, y) = (cpu.reg_ram[base + 8], cpu.reg_ram[base + 9]);
        if sprite && (x % 8 != 0 || y % 8 != 0) {
            return;
        }
    }
    panic!("no sprite was drawn off the grid (extra render: {extra})");
}

/// A state saved while a sprite draw is moved off the grid (its `r8`/`r9`
/// still to be put back) replays, in the game's render and in an extra one.
#[test]
fn williams_robotron_high_refresh_state_saved_mid_draw_replays() {
    let Some((stock, cart)) = robotron_route() else {
        return;
    };
    let (system, _, fresh) = williams_patched(&stock, &cart, ROBOTRON_PATCH, button::UP);
    let walking = system.save_state();
    for (extra, label) in [(false, "the game's render"), (true, "an extra render")] {
        let mut system = fresh();
        system.load_state(&walking).unwrap();
        system.bus_mut().input_mut().buttons = button::UP;
        step_into_moved_draw(&mut system, extra);
        assert_state_replays(&mut system, &fresh, label);
    }
}

/// Switching the patch off (or loading the state without it) while a draw in
/// the game's own render is moved off the grid puts `r8`/`r9` back as the draw
/// returns, as the patched machine does.
#[test]
fn williams_robotron_patch_off_mid_draw_restores_the_position() {
    let Some((stock, cart)) = robotron_route() else {
        return;
    };
    let (mut system, _, fresh) = williams_patched(&stock, &cart, ROBOTRON_PATCH, button::UP);
    system.bus_mut().input_mut().buttons = button::UP;
    step_into_moved_draw(&mut system, false);
    let state = system.save_state();
    let overclock = system.overclock();
    let mut toggled = fresh();
    toggled.load_state(&state).unwrap();
    toggled.set_overclock(overclock);
    toggled.insert_cart(0, cart.clone());
    assert!(toggled.patch_overclock().is_none(), "the patch is still on");
    let mut loaded = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
    loaded.insert_cart(0, cart.clone());
    loaded.set_overclock(overclock);
    loaded.load_state(&state).unwrap();
    let mut others = [("toggled", toggled), ("loaded", loaded)];
    // Until the draw (717F) has returned to its caller.
    let draw_sp = system.cpu().sp + 2;
    for _ in 0..100_000 {
        system.step();
        for (_, other) in &mut others {
            other.step();
        }
        if system.cpu().sp > draw_sp {
            break;
        }
    }
    assert!(system.cpu().sp > draw_sp, "the draw never returned");
    // One more step: the position goes back before the caller's next instruction runs.
    system.step();
    for (_, other) in &mut others {
        other.step();
    }
    let registers = |s: &System| {
        let base = usize::from(s.cpu().ps0 & 0xF8);
        (s.cpu().reg_ram[base + 8], s.cpu().reg_ram[base + 9])
    };
    let (x, y) = registers(&system);
    assert!(x % 8 == 0 && y % 8 == 0, "the patched machine left ({x}, {y}) off the grid");
    for (label, other) in &others {
        assert_eq!(registers(other), (x, y), "{label}: r8/r9 not put back");
        assert_eq!(other.cycles(), system.cycles(), "{label}: timing differs");
        assert!(other.bus().ram()[..] == system.bus().ram()[..], "{label}: RAM differs");
    }
}

/// What a render wrote: the last value of each RAM byte written outside
/// interrupts, and the bytes interrupts wrote.
#[derive(Default)]
struct RenderWrites {
    main: std::collections::BTreeMap<u16, u8>,
    interrupts: std::collections::BTreeSet<u16>,
}

/// Runs `system` until the renderer returns past `sp`. Returns the cycles it
/// took and what it wrote.
fn run_until_return(system: &mut System, sp: u16) -> (u64, RenderWrites) {
    let start = system.cycles();
    let mut writes = RenderWrites::default();
    system.set_write_watches(vec![(0x0000, 0x03FF)]);
    system.set_write_log(true);
    for _ in 0..2_000_000 {
        let main_before = system.cpu().irq_depth == 0;
        system.step();
        let main = main_before && system.cpu().irq_depth == 0;
        for hit in system.take_write_log() {
            if main {
                writes.main.insert(hit.addr, hit.value);
            } else {
                writes.interrupts.insert(hit.addr);
            }
        }
        if system.cpu().sp > sp && system.cpu().irq_depth == 0 {
            system.set_write_log(false);
            system.set_write_watches(Vec::new());
            return (system.cycles() - start, writes);
        }
    }
    panic!("the render never returned");
}

fn registers(system: &System) -> Vec<u8> {
    let base = usize::from(system.cpu().ps0 & 0xF8);
    system.cpu().reg_ram[base..base + 16].to_vec()
}

/// At each of `renders` HUD draws in `system`'s own renders, the render with
/// the patch leaves the same LCD, registers and RAM as stock from the same
/// state, with `input(frame)` held. RAM is compared as the game left it: a byte an interrupt also wrote
/// (whose value depends on how long the render took) by its last write
/// outside interrupts, if any; the interrupt requests and the timer and
/// clock counters (which follow time, not writes) and the dead stack below
/// the return not at all. Returns how many
/// HUDs were skipped (cheaper than stock) and drawn in full.
fn assert_hud_matches_stock(
    system: &mut System,
    cart: &Cart,
    renders: usize,
    input: &dyn Fn(u64) -> u16,
) -> (usize, usize) {
    let (mut skipped, mut full) = (0, 0);
    for render in 0..renders {
        let mut found = false;
        // Deaths and wave changes hold the game for a while.
        let give_up = system.frame() + 1200;
        while system.frame() < give_up {
            system.bus_mut().input_mut().buttons = input(system.frame());
            system.step();
            let cpu = system.cpu();
            if cpu.pc == 0x71F5 && cpu.irq_depth == 0 && !system.bus().undo_recording() {
                found = true;
                break;
            }
        }
        assert!(found, "render {render}: no HUD draw");
        let state = system.save_state();
        let before = system.bus().ram().to_vec();
        // 71F5 is in the renderer's body: its return address is at sp.
        let sp = system.cpu().sp + 1;
        let mut stock = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
        stock.insert_cart(0, cart.clone());
        stock.set_overclock(system.overclock());
        stock.load_state(&state).unwrap();
        let (patched_cycles, patched_writes) = run_until_return(system, sp);
        let (stock_cycles, stock_writes) = run_until_return(&mut stock, sp);
        assert!(
            system.bus().vram()[..] == stock.bus().vram()[..],
            "render {render}: the LCD differs from stock"
        );
        assert_eq!(registers(system), registers(&stock), "render {render}: registers differ");
        let timed = |addr: u16| {
            patched_writes.interrupts.contains(&addr) || stock_writes.interrupts.contains(&addr)
        };
        let value = |machine: &System, writes: &RenderWrites, addr: u16| {
            if timed(addr) {
                writes.main.get(&addr).copied().unwrap_or(before[usize::from(addr)])
            } else {
                machine.bus().ram()[usize::from(addr)]
            }
        };
        let diffs: Vec<_> = (0..0x0400u16)
            .filter(|addr| !(0x0380..=sp).contains(addr))
            .filter(|addr| ![regs::IR0, regs::IR1, regs::TM0D, regs::TM1D, regs::CLKT].contains(addr))
            .map(|addr| {
                (addr, value(system, &patched_writes, addr), value(&stock, &stock_writes, addr))
            })
            .filter(|(_, patched, stock)| patched != stock)
            .collect();
        assert!(
            diffs.is_empty(),
            "render {render}: RAM differs from stock (address, patched, stock): {diffs:X?}"
        );
        skipped += usize::from(patched_cycles < stock_cycles);
        full += usize::from(patched_cycles == stock_cycles);
    }
    (skipped, full)
}

/// Taps fire in each direction in turn, standing still until frame 3750 (the
/// score goes up), then walking a square into the robots (a life is lost).
fn robotron_fight(frame: u64) -> u16 {
    let fire = [button::A, button::B, button::C, button::D][(frame / 4 % 4) as usize];
    let fire = if frame % 4 < 3 { fire } else { 0 };
    let walk = [button::UP, button::RIGHT, button::DOWN, button::LEFT][(frame / 45 % 4) as usize];
    fire | if frame >= 3750 { walk } else { 0 }
}

/// The HUD skip leaves the screen, RAM, registers and flags exactly as a full
/// HUD draw does, while fighting in wave 1: the score changes and a life is
/// lost, and the HUD is drawn in full again each time.
#[test]
fn williams_robotron_hud_skip_matches_a_full_hud() {
    let Some((stock, cart)) = robotron_route() else {
        return;
    };
    let patch = "williams-arcade-classics/robotron-hud-skip";
    let (mut system, _, _) = williams_patched(&stock, &cart, patch, 0);
    let lives = system.bus().ram()[0xC6] & 0x3F;
    let (skipped, full) = assert_hud_matches_stock(&mut system, &cart, 220, &robotron_fight);
    let lost = lives.saturating_sub(system.bus().ram()[0xC6] & 0x3F);
    assert!(skipped >= 110, "only {skipped} of 220 HUD draws skipped");
    assert!(full >= 3, "only {full} full HUD draws: the score never changed");
    assert!(lost >= 1, "no life lost: the lives display never changed");
}

/// A state saved inside the HUD's icon draw (the HUD skip's record of the
/// draw in progress) replays identically.
#[test]
fn williams_robotron_hud_skip_state_saved_mid_hud_replays() {
    let Some((stock, cart)) = robotron_route() else {
        return;
    };
    let patch = "williams-arcade-classics/robotron-hud-skip";
    let (mut system, _, fresh) = williams_patched(&stock, &cart, patch, 0);
    let mut found = false;
    for _ in 0..4_000_000 {
        system.step();
        // 729C `call $47FA`: the second icon, inside the HUD.
        if system.cpu().pc == 0x729C && system.cpu().irq_depth == 0 {
            found = true;
            break;
        }
    }
    assert!(found, "no HUD icon draw");
    assert_state_replays(&mut system, &fresh, "inside the HUD");
}
