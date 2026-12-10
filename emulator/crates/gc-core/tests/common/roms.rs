//! ROM helpers shared by the ROM integration tests of gc-core, gc-enhance and
//! gc-host (included with `#[path]`, so the game routes stay out of the
//! library): finding the BIOS and carts, and scripted routes into games.
//! Each crate passes the enhancement registry it tests with.
#![allow(dead_code)]

use std::path::PathBuf;

use gc_core::bios::BiosError;
use gc_core::crc32::crc32;
use gc_core::enhance::Registry;
use gc_core::{Bios, StopReason, System};

/// Reports a ROM test that cannot run because a ROM is missing. With
/// `GC_REQUIRE_ROMS` set to anything but 0 (fullcheck sets it when a ROM
/// folder exists) the skip is a failure, so a renamed or missing dump cannot pass silently.
pub fn skip(why: &str) {
    if std::env::var("GC_REQUIRE_ROMS").is_ok_and(|v| v != "0") {
        panic!("GC_REQUIRE_ROMS is set, but {why}");
    }
    eprintln!("skipping: {why}");
}

pub fn rom_dir() -> PathBuf {
    gc_core::bios::default_rom_dir().unwrap_or_else(|| PathBuf::from("Roms"))
}

pub fn known_bios() -> Option<Bios> {
    let dir = rom_dir();
    if !dir.is_dir() {
        skip(&format!("ROM directory not found: {}", dir.display()));
        return None;
    }

    let bios = match Bios::find_in_dir(&dir) {
        Ok(bios) => bios,
        Err(BiosError::NotFound { .. }) => {
            skip(&format!("BIOS images are not present in {}", dir.display()));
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

/// Holds each `(start, x, y)` tap for 30 frames while running until `until`.
pub fn run_bios_tap(system: &mut System, taps: &[(u64, u32, u32)], until: u64) {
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

pub const LIGHTS_OUT: &str = "Lights Out (1997) (71-735).tgc";
/// Taps from `docs/lights-out-design.md`: select the game and solve puzzle 1.
pub const LIGHTS_OUT_TAPS: [(u64, u32, u32, u64); 6] = [
    (1200, 30, 40, 60),
    (1900, 100, 103, 60),
    (2501, 180, 151, 20),
    (2621, 18, 18, 25),
    (2696, 68, 18, 25),
    (2771, 118, 18, 25),
];

pub fn lights_out() -> Option<(Bios, gc_core::Cart)> {
    let bios = known_bios()?;
    let path = rom_dir().join(LIGHTS_OUT);
    if !path.exists() {
        skip(&format!("missing {}", path.display()));
        return None;
    }
    Some((bios, gc_core::Cart::load(&path).unwrap()))
}

/// Runs the scripted solve, returning the framebuffer CRC32 after each frame
/// in `record` (indexed from `record.start`).
pub fn run_lights_out(
    registry: Registry,
    bios: &Bios,
    cart: gc_core::Cart,
    frames: u64,
    record: std::ops::Range<u64>,
) -> (System, Vec<u32>) {
    let mut system = System::with_registry(bios.clone(), registry);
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

pub const BATMAN: &str = "Batman and Robin (1997) (71-709).tgc";

/// Boots Batman and Robin (optionally with DMA timing) and follows the
/// documented route to gameplay: Cartridge icon, A three times, Start.
pub fn batman_route(registry: Registry, dma_timing: bool) -> Option<System> {
    let bios = known_bios()?;
    let path = rom_dir().join(BATMAN);
    if !path.exists() {
        skip(&format!("missing {}", path.display()));
        return None;
    }
    let cart = gc_core::Cart::load(&path).unwrap();
    assert_eq!(cart.original_crc, 0xB336_E530);
    let mut system = System::with_registry(bios, registry);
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
