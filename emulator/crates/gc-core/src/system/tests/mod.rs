use super::*;
use crate::bios::{INTERNAL_SIZE, KERNEL_SIZE};

/// Stands in for a speed-changing enhancement (the high-refresh patch's
/// id) so the core's overclock plumbing is tested without `gc-enhance`.
struct StubOverclock;

impl crate::enhance::Enhancement for StubOverclock {
    fn id(&self) -> &'static str {
        "sonic-jam/high-refresh"
    }
    fn overclock(&self) -> Option<u32> {
        Some(800)
    }
}

/// Stand-ins for built-in patches (the table is in `gc-enhance`): the
/// same targets and effects, so the core's handling of them is tested.
fn test_patch(
    id: &'static str,
    crc: u32,
    size: usize,
    enhancement: Option<&'static str>,
    display_holds: &'static [crate::patches::DisplayHold],
) -> &'static crate::patches::Patch {
    Box::leak(Box::new(crate::patches::Patch {
        id,
        game: "Test",
        name: id,
        description: "",
        cart_crc: crc,
        cart_size: size,
        default_enabled: false,
        experimental: false,
        rom_edits: &[],
        display_holds,
        enhancement,
        runtime: enhancement.is_some_and(|e| e.starts_with("sonic")),
        overclock: None,
    }))
}

fn patch(id: &str) -> &'static crate::patches::Patch {
    const SONIC: (u32, usize) = (0x8B4A_63F9, 0x20_0000);
    const LIGHTS_OUT: (u32, usize) = (0x496E_FA62, 0x8000);
    match id {
        "sonic-jam/high-refresh-movement" => test_patch(
            "sonic-jam/high-refresh-movement",
            SONIC.0,
            SONIC.1,
            Some("sonic-jam/high-refresh"),
            &[],
        ),
        "sonic-jam/physics" => test_patch(
            "sonic-jam/physics",
            SONIC.0,
            SONIC.1,
            Some("sonic-jam/physics"),
            &[],
        ),
        "lights-out/colour" => test_patch(
            "lights-out/colour",
            LIGHTS_OUT.0,
            LIGHTS_OUT.1,
            Some("lights-out/colour"),
            &[],
        ),
        "lights-out/no-flicker" => test_patch(
            "lights-out/no-flicker",
            LIGHTS_OUT.0,
            LIGHTS_OUT.1,
            None,
            &[crate::patches::DisplayHold {
                mmu: 0x40,
                entry: 0x55D0,
            }],
        ),
        _ => unreachable!("{id}"),
    }
}

const STUB_REGISTRY: crate::enhance::Registry = crate::enhance::Registry {
    create: |request| {
        (request.id == "sonic-jam/high-refresh")
            .then(|| Box::new(StubOverclock) as Box<dyn crate::enhance::Enhancement>)
    },
    always_on: &[],
    ids: &["sonic-jam/high-refresh"],
};

fn sonic_speed_cart() -> Cart {
    let patch = patch("sonic-jam/high-refresh-movement");
    let mut cart = Cart::from_bytes(&vec![0; patch.cart_size]).unwrap();
    cart.original_crc = patch.cart_crc;
    cart
}

#[test]
fn high_refresh_overclock_restores_configured_speed_and_dma_cost() {
    let patch = patch("sonic-jam/high-refresh-movement");
    let original = sonic_speed_cart();
    for slot in 0..2 {
        for speed in [OVERCLOCK_STOCK, 250, 800] {
            let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
            let mut system = System::with_registry(bios, STUB_REGISTRY);
            system.set_dma_timing(true);
            system.set_overclock(speed);
            system.overclock_remainder = 1;
            system.insert_cart(slot, original.clone().with_patches(&[patch]).unwrap());
            assert_eq!(system.overclock(), 800);
            assert_eq!(system.patch_overclock(), Some(800));
            assert_eq!(
                system.machine.bus.dma_cycles_per_kilopixel,
                DMA_CYCLES_PER_KILOPIXEL * OVERCLOCK_STOCK / 800
            );
            if speed != 800 {
                assert_eq!(system.overclock_remainder, 0);
            }

            let state = system.save_state();
            system.power_on();
            system.reset();
            system.load_state(&state).unwrap();
            assert_eq!(system.overclock(), 800);
            system.insert_cart(slot, original.clone());
            assert_eq!(system.overclock(), speed);
            assert_eq!(system.patch_overclock(), None);
            assert_eq!(
                system.machine.bus.dma_cycles_per_kilopixel,
                DMA_CYCLES_PER_KILOPIXEL * OVERCLOCK_STOCK / speed
            );

            system.insert_cart(slot, original.clone().with_patches(&[patch]).unwrap());
            system.set_overclock(150);
            assert_eq!(system.overclock(), 800);
            system.eject_cart(slot);
            assert_eq!(system.overclock(), 150);
        }
    }
}

#[test]
fn warm_reset_leaves_the_uart_idle_and_sends_nothing() {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut system = System::new(bios);
    system.poke(regs::URTC, crate::uart::URTC_TX_ENABLE | 0x0C);
    system.reset();
    assert!(system.bus().uart().sent().is_empty());
    assert_eq!(system.bus().reg(regs::URTS), 0x42);
    assert_eq!(system.bus().reg(regs::URTC), 0);
}

#[test]
fn vblank_cycle_does_not_overflow_on_long_runs() {
    assert_eq!(vblank_cycle(1), checked_vblank(1));
    for n in [3_335_999, 3_336_000, 100_000_000] {
        assert_eq!(vblank_cycle(n), checked_vblank(n));
        assert!(vblank_cycle(n + 1) > vblank_cycle(n));
    }
}

fn checked_vblank(n: u64) -> u64 {
    u64::try_from(u128::from(n) * u128::from(CPU_HZ) * 1_000_000 / u128::from(REFRESH_UHZ))
        .unwrap()
}

#[test]
fn high_refresh_overclock_keeps_machine_and_halted_time_unscaled() {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut system = System::with_registry(bios, STUB_REGISTRY);
    let physics = patch("sonic-jam/physics");
    let patch = patch("sonic-jam/high-refresh-movement");
    let original = sonic_speed_cart();
    system.insert_cart(0, original.clone().with_patches(&[physics]).unwrap());
    assert_eq!(system.overclock(), OVERCLOCK_STOCK);
    system.insert_cart(1, original.with_patches(&[patch]).unwrap());
    assert_eq!(system.overclock(), 800);

    let mut info = StepInfo {
        cycles: 800,
        halted: false,
        took_interrupt: None,
        unknown_opcode: None,
    };
    assert_eq!(system.machine_cycles(&info), 100);
    info.halted = true;
    assert_eq!(system.machine_cycles(&info), 800);
    for _ in 0..3 {
        assert_eq!(system.run_frame(), StopReason::Done);
        assert!(system.machine.cycles >= vblank_cycle(system.machine.frame));
        assert!(system.machine.cycles - vblank_cycle(system.machine.frame) < 16);
    }
    system.eject_cart(1);
    assert_eq!(system.overclock(), OVERCLOCK_STOCK);
}

#[test]
fn auto_power_off_override_only_targets_the_verified_kernel_counter_read() {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut system = System::with_registry(bios, STUB_REGISTRY);
    // Exercise address scoping without requiring local BIOS ROM files.
    system.auto_power_off.bios = Some(auto_power_off::IdleBios::ORIGINAL);
    system.set_auto_power_off_disabled(true);

    for launch in [
        LaunchState::Bios,
        LaunchState::Launched,
        LaunchState::Unknown,
    ] {
        system.machine.launch = launch;
        for window in 0..4 {
            system.machine.cpu.pc = 0x3234 + window as u16 * 0x2000;
            system.machine.bus.banks[window] = Bank {
                source: BankSource::Kernel,
                offset: 0xA000,
            };
            system.machine.bus.ram[usize::from(auto_power_off::COUNTER)] = 1;
            system.apply_freezes();
            assert_eq!(
                system.machine.bus.ram[usize::from(auto_power_off::COUNTER)],
                auto_power_off::COUNTER_RESET
            );
        }
    }

    for (pc, source, offset, enabled, supported) in [
        (0x3233, BankSource::Kernel, 0xA000, true, true),
        (0x3235, BankSource::Kernel, 0xA000, true, true),
        (0x3234, BankSource::Kernel, 0x8000, true, true),
        (0x3234, BankSource::Cart(0), 0xA000, true, true),
        (0x1234, BankSource::Kernel, 0xA000, true, true),
        (0xA234, BankSource::Kernel, 0xA000, true, true),
        (0x3234, BankSource::Kernel, 0xA000, false, true),
        (0x3234, BankSource::Kernel, 0xA000, true, false),
    ] {
        system.machine.cpu.pc = pc;
        system.machine.bus.banks[0] = Bank { source, offset };
        system.set_auto_power_off_disabled(enabled);
        system.auto_power_off.bios = supported.then_some(auto_power_off::IdleBios::ORIGINAL);
        system.refresh_freezes();
        system.machine.bus.ram[usize::from(auto_power_off::COUNTER)] = 1;
        system.apply_freezes();
        assert_eq!(system.machine.bus.ram[usize::from(auto_power_off::COUNTER)], 1);
    }
}

mod cheats;

#[test]
fn lights_out_presentation_patch_is_scoped_to_inserted_carts() {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut system = System::with_registry(bios, STUB_REGISTRY);
    let patch = patch("lights-out/colour");

    let requested = |s: &System| s.requested_enhancements().collect::<Vec<_>>();
    assert!(requested(&system).is_empty());
    for slot in 0..2 {
        let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
        cart.original_crc = patch.cart_crc;
        cart.patches.push(patch);
        system.insert_cart(slot, cart);
        assert_eq!(requested(&system), [("lights-out/colour", slot)]);
        assert!(system.eject_cart(slot).is_some());
        assert!(requested(&system).is_empty());
    }
}

#[test]
fn an_active_display_hold_is_saved_and_restored() {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut system = System::with_registry(bios, STUB_REGISTRY);
    let no_flicker = patch("lights-out/no-flicker");
    let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
    cart.original_crc = no_flicker.cart_crc;
    cart.patches.push(no_flicker);
    system.insert_cart(0, cart);
    let hold = ActiveHold { sp: 0x100, since_frame: 0 };
    system.display_hold = Some(hold);
    let state = system.save_state();
    system.display_hold = None;
    system.load_state(&state).unwrap();
    assert_eq!(system.display_hold, Some(hold));
    assert_eq!(system.twin().unwrap().display_hold, Some(hold));
}

#[test]
fn display_hold_sections_are_checked() {
    let hold = ActiveHold { sp: 0x1234, since_frame: 7 };
    let bytes = hold.encode();
    assert_eq!(ActiveHold::decode(&bytes, 7), Ok(hold));
    assert!(ActiveHold::decode(&bytes, 6).is_err(), "starts after the state's frame");
    assert!(ActiveHold::decode(&bytes[..9], 7).is_err());
    let mut long = bytes.clone();
    long.push(0);
    assert!(ActiveHold::decode(&long, 7).is_err());
    assert!(ActiveHold::decode(&[], 7).is_err());
}

#[test]
fn presentation_patch_toggle_preserves_an_active_unchanged_display_hold() {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut system = System::with_registry(bios, STUB_REGISTRY);
    let no_flicker = patch("lights-out/no-flicker");
    let colour = patch("lights-out/colour");

    let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
    cart.original_crc = no_flicker.cart_crc;
    cart.patches.push(no_flicker);
    system.insert_cart(0, cart.clone());
    system.display_hold = Some(ActiveHold {
        sp: 0x100,
        since_frame: 10,
    });

    cart.patches.push(colour);
    system.insert_cart(0, cart);
    assert_eq!(
        system.display_hold,
        Some(ActiveHold {
            sp: 0x100,
            since_frame: 10,
        })
    );

    let replacement = Cart::from_bytes(&[1; 0x8000]).unwrap();
    system.insert_cart(0, replacement);
    assert_eq!(system.display_hold, None);
}

#[test]
fn frame_timing_matches_refresh() {
    assert_eq!(vblank_cycle(1), 92_573);
    // 60 seconds worth of frames should land within one frame of 60 * CPU_HZ.
    let frames = 59_732_155 * 60 / 1_000_000;
    let diff = (vblank_cycle(frames) as i64 - (60 * CPU_HZ) as i64).abs();
    assert!(diff < 92_574);
}

/// Stands in for an enhancement that mixes the DAC with the tones, as
/// `gc-enhance`'s `music-and-samples` does.
struct StubDacMix;

impl crate::enhance::Enhancement for StubDacMix {
    fn id(&self) -> &'static str {
        "music-and-samples"
    }
    fn mixes_dac_with_tones(&self) -> bool {
        true
    }
}

#[test]
fn dac_mixing_follows_the_host_setting_or_a_patch_enhancement() {
    const REGISTRY: crate::enhance::Registry = crate::enhance::Registry {
        create: |request| {
            (request.id == "music-and-samples")
                .then(|| Box::new(StubDacMix) as Box<dyn crate::enhance::Enhancement>)
        },
        always_on: &[],
        ids: &["music-and-samples"],
    };
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut system = System::with_registry(bios, REGISTRY);
    let mixes = |s: &System| s.machine.bus.audio().mixes_dac_with_tones();
    assert!(!mixes(&system));
    let patch = test_patch(
        "test/music-under-samples",
        0x496E_FA62,
        0x8000,
        Some("music-and-samples"),
        &[],
    );
    let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
    cart.original_crc = patch.cart_crc;
    cart.patches.push(patch);
    system.insert_cart(0, cart);
    assert!(mixes(&system));
    let state = system.save_state();
    system.reset();
    system.load_state(&state).unwrap();
    assert!(mixes(&system));
    assert!(mixes(&system.twin().unwrap()));
    assert!(system.eject_cart(0).is_some());
    assert!(!mixes(&system));
    // The host setting mixes without a patch, and an eject does not clear it.
    system.audio_mut().set_mix_dac_with_tones(true);
    assert!(mixes(&system));
    system.reset();
    assert!(mixes(&system));
    system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
    assert!(system.eject_cart(0).is_some());
    assert!(mixes(&system));
}

struct StubBlitLoss;

impl crate::enhance::Enhancement for StubBlitLoss {
    fn id(&self) -> &'static str {
        "blit-irq-loss"
    }
    fn blit_irq_loss(&self) -> bool {
        true
    }
}

#[test]
fn blit_irq_loss_follows_the_host_setting_or_a_patch_enhancement() {
    const REGISTRY: crate::enhance::Registry = crate::enhance::Registry {
        create: |request| {
            (request.id == "blit-irq-loss")
                .then(|| Box::new(StubBlitLoss) as Box<dyn crate::enhance::Enhancement>)
        },
        always_on: &[],
        ids: &["blit-irq-loss"],
    };
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut system = System::with_registry(bios, REGISTRY);
    assert!(!system.blit_irq_loss());
    let patch = test_patch(
        "test/hardware-round-timer",
        0x496E_FA62,
        0x8000,
        Some("blit-irq-loss"),
        &[],
    );
    let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
    cart.original_crc = patch.cart_crc;
    cart.patches.push(patch);
    system.insert_cart(0, cart);
    // The patch's request turns the model on without the host setting.
    assert!(system.blit_irq_loss());
    assert!(!system.blit_irq_loss_setting());
    let twin = system.twin().unwrap();
    assert!(twin.blit_irq_loss());
    assert!(!twin.blit_irq_loss_setting());
    system.machine.bus.open_blit_mask(12_000);
    assert_ne!(system.machine.bus.blit_mask.window(), (0, 0, 0));
    // Ejecting the cart drops the request and closes the open window.
    assert!(system.eject_cart(0).is_some());
    assert!(!system.blit_irq_loss());
    assert_eq!(system.machine.bus.blit_mask.window(), (0, 0, 0));
    // The host setting turns it on without a patch and survives an eject.
    system.set_blit_irq_loss(true);
    system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
    assert!(system.eject_cart(0).is_some());
    assert!(system.blit_irq_loss());
}
