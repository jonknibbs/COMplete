//! ROM integration tests of the Sonic Jam physics prototype: spin dash, jumps
//! and pacing. Split from rom_boot.rs so the two binaries run in parallel.

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;

use gc_core::{Cart, StopReason, System, button};
use gc_core::regs;
use roms::*;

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

/// From power-on, through the menus (Sonic chosen) into the first level.
fn play_into_sonic_jam(system: &mut System) {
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

}

/// Jumps while running right, lets go of Right in the air, and checks the
/// arc rises, keeps its speed and lands on the floor it left.
fn check_jump_keeps_momentum(system: &mut System) {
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

    play_into_sonic_jam(&mut system);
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

    check_jump_keeps_momentum(&mut system);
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
