//! The overclock and host settings across loads.

use super::*;

/// Steps until `frames` vblanks have passed, returning (non-halted CPU cycles,
/// halted cycles).
fn run_counting(sys: &mut System, frames: u64) -> (u64, u64) {
    let (mut cpu, mut halted) = (0, 0);
    while sys.machine.frame < frames {
        let info = sys.step();
        if info.halted {
            halted += u64::from(info.cycles);
        } else {
            cpu += u64::from(info.cycles);
        }
    }
    (cpu, halted)
}

#[test]
fn overclock_converts_cpu_cycles_exactly() {
    for percent in [125, 200, 300, 400, 600, 800] {
        let mut sys = fixture();
        sys.set_overclock(percent);
        let (cpu, halted) = run_counting(&mut sys, 6);
        assert!(halted > 0, "fixture should halt for DMA");
        let expected = halted + cpu * 100 / u64::from(percent);
        assert!(
            sys.machine.cycles == expected || sys.machine.cycles == expected + 1,
            "{percent}%: {} vs {expected}",
            sys.machine.cycles
        );
    }
}

#[test]
fn overclock_speeds_cpu_but_keeps_machine_clock() {
    let mut stock = fixture();
    let mut fast = fixture();
    fast.set_overclock(250);
    let (stock_cpu, _) = run_counting(&mut stock, 8);
    let (fast_cpu, _) = run_counting(&mut fast, 8);
    assert!(fast_cpu * 10 >= stock_cpu * 24, "{fast_cpu} vs {stock_cpu}");
    assert_eq!(stock.machine.frame, fast.machine.frame);
    assert!(stock.machine.cycles.abs_diff(fast.machine.cycles) < 64);
    // Peripheral interrupts advance with machine time, not CPU speed; the
    // program-driven DMA count (0x80) rises with CPU speed.
    for (_, counter) in COUNTERS.into_iter().filter(|&(_, c)| c != 0x80) {
        let a = stock.machine.bus.ram[counter as usize];
        let b = fast.machine.bus.ram[counter as usize];
        assert!(
            (a.wrapping_sub(b) as i8).abs() <= 1,
            "counter {counter:02X}: {a} vs {b}"
        );
    }
    assert!(fast.machine.bus.ram[0x80] > stock.machine.bus.ram[0x80]);
    assert_eq!(
        stock.machine.bus.ram[0x82], fast.machine.bus.ram[0x82],
        "vblank count"
    );
}

#[test]
fn stock_overclock_is_bit_identical() {
    let mut plain = fixture();
    let mut toggled = fixture();
    toggled.set_overclock(330);
    toggled.set_overclock(100);
    for _ in 0..5 {
        plain.run_frame();
        toggled.run_frame();
    }
    assert_eq!(plain.machine.cycles, toggled.machine.cycles);
    assert!(plain.save_state() == toggled.save_state());
}

#[test]
fn eightfold_overclock_keeps_peripherals_at_machine_speed() {
    let mut stock = fixture();
    let mut fast = fixture();
    fast.set_overclock(800);
    assert_eq!(fast.overclock(), 800);
    stock.machine.bus.audio.set_capture(true);
    fast.machine.bus.audio.set_capture(true);
    let (stock_cpu, _) = run_counting(&mut stock, 8);
    let (fast_cpu, _) = run_counting(&mut fast, 8);
    assert!(fast_cpu > stock_cpu);
    assert_eq!(stock.machine.frame, fast.machine.frame);
    assert!(stock.machine.cycles.abs_diff(fast.machine.cycles) < 64);
    for (_, counter) in COUNTERS.into_iter().filter(|&(_, c)| c != 0x80) {
        let a = stock.machine.bus.ram[counter as usize];
        let b = fast.machine.bus.ram[counter as usize];
        assert!(
            (a.wrapping_sub(b) as i8).abs() <= 1,
            "counter {counter:02X}: {a} vs {b}"
        );
    }
    let stock_samples = stock.machine.bus.audio.drain_samples().count();
    let fast_samples = fast.machine.bus.audio.drain_samples().count();
    assert!(stock_samples > 0);
    assert!(stock_samples.abs_diff(fast_samples) <= 1);
}

#[test]
fn host_settings_are_kept_across_power_on_and_loads() {
    let mut sys = fixture();
    sys.set_overclock(1000);
    assert_eq!(sys.overclock(), crate::system::OVERCLOCK_MAX);
    sys.set_overclock(50);
    assert_eq!(sys.overclock(), crate::system::OVERCLOCK_MIN);
    assert!(!sys.auto_power_off_disable_supported());
    sys.set_auto_power_off_disabled(true);
    sys.machine.bus.ram[0x012F] = 0;
    sys.step();
    assert_eq!(sys.machine.bus.ram[0x012F], 0);
    sys.run_frame();
    let state = sys.save_state();
    sys.set_overclock(175);
    sys.set_auto_power_off_disabled(false);
    sys.load_state(&state).unwrap();
    assert_eq!(sys.overclock(), 175);
    assert!(!sys.auto_power_off_disabled());
    sys.set_auto_power_off_disabled(true);
    sys.power_on();
    sys.reset();
    assert_eq!(sys.overclock(), 175);
    assert!(sys.auto_power_off_disabled());
}
