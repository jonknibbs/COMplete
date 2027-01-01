//! The open BIOS left idle and switched off and on, with the built-in images,
//! so these run without any dumps.

use gc_core::bus::button;
use gc_core::{Bios, System};

/// The BIOS's idle countdown.
const COUNTDOWN: u16 = 0x012F;

/// The open BIOS at its menu.
fn menu() -> System {
    let bios = Bios::from_bytes(
        include_bytes!("../../../demo/open-internal.bin"),
        include_bytes!("../../../demo/open-kernel.bin"),
    )
    .unwrap();
    let mut system = System::new(bios);
    for _ in 0..1500 {
        system.run_frame();
        assert!(!system.switched_off(), "the start-up is not off");
    }
    system
}

fn run(system: &mut System, frames: u32) {
    for _ in 0..frames {
        system.run_frame();
    }
}

fn press_power(system: &mut System) {
    system.input_mut().buttons = button::POWER;
    run(system, 6);
    system.input_mut().buttons = 0;
}

#[test]
fn the_idle_open_bios_stays_on_when_asked_to() {
    for keep_on in [false, true] {
        let mut system = menu();
        assert!(system.auto_power_off_disable_supported());
        system.set_auto_power_off_disabled(keep_on);
        system.poke(COUNTDOWN, 2);
        // It counts every other second: enough for 2, and the wait after.
        run(&mut system, 600);
        assert_eq!(system.switched_off(), !keep_on);
    }
}

#[test]
fn power_switches_the_open_bios_off_and_on() {
    let mut system = menu();
    system.set_auto_power_off_disabled(true);
    press_power(&mut system);
    run(&mut system, 120);
    assert!(system.switched_off());

    let state = system.save_state();
    system.load_state(&state).unwrap();
    assert!(!system.switched_off(), "counted afresh");
    run(&mut system, 60);
    assert!(system.switched_off());
    let mut reset = system.twin().unwrap();
    run(&mut reset, 60);
    assert!(reset.switched_off());
    reset.reset();
    assert!(!reset.switched_off());

    press_power(&mut system);
    run(&mut system, 120);
    assert!(!system.switched_off());
}
