//! Colour packs end to end. The emulator carries one small pack of its own,
//! `data/rectangles.gcpack`, made for a homebrew cart built here, so the
//! format, the loader and the render path are covered with no game's packs
//! installed. The shipped packs live in their own repository; when its folder
//! is present (see [`colour_pack::default_pack_dir`]), every one of them must
//! also parse and round-trip.

use gc_core::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
use gc_core::{Cart, System};
use gc_host::colour_pack::{self, ColourPack};

/// The homebrew cart's first bytes: header, then code at `20:4020` that blits
/// a 16x16 rectangle from cart bank `$22` to VRAM, LCD on.
/// Assembled with the studio's `gcs asm` from:
///
/// ```text
///         .title "RECTS"
///         .entry start
///         .bank $20
///         .org $4020
/// start:  mov DMBR, #$11
///         mov DMX1, #0
///         mov DMY1, #0
///         mov DMDX, #15
///         mov DMDY, #15
///         mov DMX2, #8
///         mov DMY2, #8
///         mov DMPL, #$E4
///         mov DMVP, #0
///         mov LCDC, #$80             ; LCD on, showing VRAM page 0
///         mov DMC, #$83              ; ROM to VRAM, opaque: runs at the halt
/// .wait:  halt
///         br .wait
/// ```
const CART_START: [u8; 0x44] = [
    0x00, 0x20, 0x40, 0x20, 0x03, 0x54, 0x69, 0x67, 0x65, 0x72, 0x44, 0x4D, 0x47, 0x43, 0x00, 0x00,
    0x00, 0x52, 0x45, 0x43, 0x54, 0x53, 0x20, 0x20, 0x20, 0x20, 0x00, 0x00, 0xA5, 0x00, 0x00, 0x00,
    0x58, 0x11, 0x3C, 0x58, 0x00, 0x35, 0x58, 0x00, 0x36, 0x58, 0x0F, 0x37, 0x58, 0x0F, 0x38, 0x58,
    0x08, 0x39, 0x58, 0x08, 0x3A, 0x58, 0xE4, 0x3B, 0x58, 0x00, 0x3D, 0x58, 0x80, 0x30, 0x58, 0x83,
    0x34, 0xF1, 0xD8, 0xFD,
];

/// Internal-ROM code at `$1020`, in place of the BIOS: select cart slot 0,
/// map bank `$20` at `$4000` and jump to the cart, which counts as its launch.
/// `mov P3, #$40` / `mov MMU2, #$20` / `jmp $4020`.
const BOOT: [u8; 8] = [0xCF, 0x40, 0x58, 0x20, 0x26, 0x98, 0x40, 0x20];

/// Cart bank `$22` (DMA bank `$11`), where the rectangle's artwork is.
const ART: usize = 0x4000;

/// A 256 KiB cart: the code, and a 16x16 rectangle whose left half is pen 3
/// and right half pen 1 (the pack's regions split it elsewhere), 64 bytes per row as DMA reads ROM artwork.
fn homebrew_cart() -> Vec<u8> {
    let mut rom = vec![0xFF; 0x4_0000];
    rom[..CART_START.len()].copy_from_slice(&CART_START);
    for row in 0..16 {
        let at = ART + row * 64;
        rom[at..at + 4].copy_from_slice(&[0xFF, 0xFF, 0x55, 0x55]);
    }
    rom
}

fn homebrew_system() -> System {
    let mut internal = [0; INTERNAL_SIZE];
    internal[0x20..0x20 + BOOT.len()].copy_from_slice(&BOOT);
    let mut system = System::new(Bios::from_bytes(&internal, &[0; KERNEL_SIZE]).unwrap());
    system.insert_cart(0, Cart::from_bytes(&homebrew_cart()).unwrap());
    system
}

/// Shade 0 of the pack's red ramp, and shades 0 and 3 of its blue one. With
/// the LCD palette the cart sets, artwork pen 3 shows as LCD pen 0 and pen 1
/// as LCD pen 3, and a ramp is indexed by the LCD pen.
const RED_0: [u8; 3] = [100, 0, 0];
const BLUE_0: [u8; 3] = [0, 0, 100];
const BLUE_3: [u8; 3] = [0, 0, 250];

#[test]
fn test_pack_colours_the_homebrew_cart() {
    let text = include_str!("data/rectangles.gcpack");
    let pack = ColourPack::parse(text).unwrap();
    let cart = homebrew_cart();
    assert_eq!(
        format!("{:08X}", gc_core::crc32::crc32(&cart)),
        format!("{:08X}", pack.cart_crc),
        "the pack's cart line must name the homebrew cart"
    );
    assert_eq!(ColourPack::parse(&pack.to_text()).unwrap(), pack);

    let mut system = homebrew_system();
    colour_pack::install(&mut system, Some(pack));
    for _ in 0..3 {
        system.run_frame();
    }
    let rgba = system.framebuffer_rgba();
    let count = |colour: [u8; 3]| rgba.chunks(4).filter(|p| p[..3] == colour).count();
    // The region map gives columns 0-3 the red ramp and 4-15 the blue one; the
    // artwork is pen 3 in columns 0-7 and pen 1 in 8-15.
    assert_eq!(
        (count(RED_0), count(BLUE_0), count(BLUE_3)),
        (64, 64, 128),
        "each pixel takes its region's ramp, at its own pen's shade"
    );

    // Without the pack the same frame has neither colour.
    let mut plain = homebrew_system();
    for _ in 0..3 {
        plain.run_frame();
    }
    let rgba = plain.framebuffer_rgba();
    assert!(rgba.chunks(4).all(|p| ![RED_0, BLUE_0, BLUE_3].contains(&[p[0], p[1], p[2]])));
}

#[test]
fn shipped_colour_packs_parse_and_round_trip() {
    let Some(dir) = colour_pack::default_pack_dir() else {
        eprintln!("skipped: no colour packs folder (set {})", colour_pack::PACK_DIR_ENV);
        return;
    };
    let mut packs: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "gcpack"))
        .collect();
    packs.sort();
    assert!(!packs.is_empty(), "no .gcpack files in {}", dir.display());
    for path in packs {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        let pack = ColourPack::parse(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        let again = ColourPack::parse(&pack.to_text())
            .unwrap_or_else(|e| panic!("{name}: written pack does not parse: {e}"));
        assert!(again == pack, "{name}: pack changes when written and parsed again");
    }
}
