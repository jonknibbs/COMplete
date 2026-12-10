//! ROM tests of the Robotron high-refresh and HUD-skip patches.

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;
use gc_core::{Cart, System, button};
use gc_core::regs;
use roms::*;

mod high_refresh_common;
use high_refresh_common::*;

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
