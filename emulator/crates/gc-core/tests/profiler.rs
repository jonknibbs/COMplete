//! The CPU profiler watches without changing the machine.

use gc_core::profiler::Key;
use gc_core::{Bios, System};

fn bios() -> Option<Bios> {
    let dir = gc_core::bios::default_rom_dir()?;
    match Bios::find_in_dir(&dir) {
        Ok(bios) => Some(bios),
        Err(error) => {
            eprintln!("skipping profiler ROM test: {error}");
            None
        }
    }
}

#[test]
fn profiling_the_bios_boot_leaves_emulation_unchanged_and_accounts_every_cycle() {
    let Some(bios) = bios() else {
        return;
    };
    let mut plain = System::new(bios.clone());
    let mut profiled = System::new(bios);
    profiled.set_profiling(true);
    for _ in 0..600 {
        plain.run_frame();
        profiled.run_frame();
    }
    assert_eq!(plain.save_state(), profiled.save_state());

    let profiler = profiled.profiler().unwrap();
    assert_eq!(profiler.total_cycles(), profiled.cycles());
    assert!(profiler.irq_cycles() > 0, "the system tick interrupts the boot");
    assert!(profiler.frame_summary().frames >= 599);
    let routines = profiler.routines();
    assert!(routines.keys().any(|k| matches!(k, Key::Func(_))));
    assert!(routines.keys().any(|k| matches!(k, Key::Irq(..))));
    let charged: u64 = routines.values().map(|r| r.self_cycles).sum();
    assert_eq!(charged, profiler.total_cycles());
}
