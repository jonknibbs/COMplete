//! The LCD: the pen palette and the scan-out from VRAM to the framebuffer.

use crate::bus::GameComBus;
use crate::regs;
use crate::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// MAME palette pens: 0 = black .. 4 = white (RGB).
pub const PENS: [[u8; 3]; 5] = [
    [0x00, 0x00, 0x00],
    [0x0F, 0x4F, 0x2F],
    [0x6F, 0x8F, 0x4F],
    [0x8F, 0xCF, 0x8F],
    [0xDF, 0xFF, 0x8F],
];

/// LCD pen indices for the four packed pixel values.
pub fn lcd_palette(lcdc: u8) -> [u8; 4] {
    match lcdc & 0x30 {
        0x00 => [4, 3, 2, 0],
        0x10 | 0x20 => [4, 3, 1, 0],
        _ => [4, 2, 1, 0],
    }
}

/// Renders VRAM into `framebuffer` the way MAME's scanline timer does.
///
/// The LCD scans columns: VRAM row `x` (40 bytes) holds the 160 vertical
/// pixels of screen column `x`, two bits each, MSB first.
pub(crate) fn render(bus: &mut GameComBus, framebuffer: &mut [u8; SCREEN_WIDTH * SCREEN_HEIGHT]) {
    let lcdc = bus.reg(regs::LCDC);
    if lcdc & 0x80 == 0 {
        framebuffer.fill(0);
        if let Some(prov) = bus.probes.provenance_mut() {
            prov.capture_screen(None);
        }
        return;
    }
    let base = if lcdc & 0x40 != 0 { 0x2000 } else { 0 };
    if let Some(prov) = bus.probes.provenance_mut() {
        prov.capture_screen(Some(base));
    }
    let pal = lcd_palette(lcdc);
    for x in 0..SCREEN_WIDTH {
        let line = &bus.vram[base + 40 * x..base + 40 * x + 40];
        for (i, &p) in line.iter().enumerate() {
            for k in 0..4 {
                let y = i * 4 + k;
                framebuffer[y * SCREEN_WIDTH + x] = pal[((p >> (6 - 2 * k)) & 3) as usize];
            }
        }
    }
}
