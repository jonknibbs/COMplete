//! Helpers shared by the high-refresh ROM tests (included as a module by
//! each test file, so this folder is not a test crate of its own).
#![allow(dead_code)]

use super::roms::*;
use gc_core::{Cart, StopReason, System};

/// Steps until a draw-only render (an enhancement recording writes to undo)
/// has run 300 steps.
pub fn step_into_draw_only(system: &mut System) {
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
pub fn assert_patch_off_mid_render_finishes_it(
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
pub fn assert_mid_draw_only_state_replays(system: &mut System, fresh: &dyn Fn() -> System) {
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

pub const WILLIAMS: &str = "Williams Arcade Classics (1997) (71-722).tgc";

/// A Williams game booted at stock speed into its first moments of play,
/// with the inputs of its `williams-*-play` fixture (frames as `run`).
pub fn williams_route(
    until: u64,
    taps: &[(u64, u32, u32)],
    presses: &[(u64, u16)],
) -> Option<(System, Cart)> {
    let bios = known_bios()?;
    let path = rom_dir().join(WILLIAMS);
    if !path.exists() {
        skip(&format!("missing {}", path.display()));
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
pub fn assert_state_replays(system: &mut System, fresh: &dyn Fn() -> System, label: &str) {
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
pub const FLIP_SERVICE: u16 = 0x4950;

/// Steps an extra render to the given phase: inside its page flip (the undo
/// log is off), or, with `after`, back recording after the flip.
pub fn step_into_extra_flip(system: &mut System, after: bool) {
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
pub fn williams_patched(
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

/// CPU speed an enabled patch's enhancement sets.
pub fn system_overclock_of(patch: &'static gc_core::patches::Patch) -> u32 {
    let mut system = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
    let cart = gc_core::Cart::load(&rom_dir().join(BATMAN)).unwrap();
    system.insert_cart(0, cart.with_patches(&[patch]).unwrap());
    system.overclock()
}
