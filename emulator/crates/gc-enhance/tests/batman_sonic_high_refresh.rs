//! ROM tests of the Batman and Robin and Sonic Jam high-refresh enhancements:
//! their states replay, mid-render too, and the game keeps its speed.

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;
use gc_core::crc32::crc32;
use gc_core::{Cart, StopReason, System, button};
use gc_core::regs;
use roms::*;

mod high_refresh_common;
use high_refresh_common::*;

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
        (updates, x, flips, distinct, system.overclock())
    };
    let (stock_updates, stock_x, stock_flips, stock_distinct, _) = run(false);
    let (updates, x, flips, distinct, speed) = run(true);
    // 6x in gameplay; stock speed from power-on until the game reaches it.
    assert_eq!(speed, 600);
    assert_eq!(system_overclock_of(patch), 100);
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
