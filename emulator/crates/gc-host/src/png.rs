//! Minimal dependency-free PNG writer (8-bit RGB, stored/uncompressed deflate).
//!
//! File size is not a concern for the small Game.com screen; what matters is that
//! headless tools can emit an image any viewer (or an LLM) can open directly.

use gc_core::crc32::crc32;

/// Encodes `rgba` (row-major, 4 bytes per pixel) as an RGB PNG.
pub fn encode_rgba(width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(rgba.len(), width * height * 4, "RGBA buffer size mismatch");
    assert!(width > 0 && height > 0, "a PNG has at least one pixel");
    // Raw scanlines: filter byte 0 followed by RGB triples.
    let mut raw = Vec::with_capacity(height * (1 + width * 3));
    for row in rgba.chunks_exact(width * 4) {
        raw.push(0);
        for px in row.as_chunks::<4>().0 {
            raw.extend_from_slice(&px[..3]);
        }
    }

    let mut out = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 64);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit, truecolour, deflate, no filter, no interlace
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &zlib_stored(&raw));
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut blocks = data.chunks(65535).peekable();
    if blocks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(block) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        let len = block.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

/// Tiles equally sized RGBA images into a grid with `cols` columns and a
/// 1-pixel separator of `gap_rgb`. Returns (width, height, rgba).
pub fn contact_sheet(
    tile_w: usize,
    tile_h: usize,
    cols: usize,
    tiles: &[&[u8]],
    gap_rgb: [u8; 3],
) -> (usize, usize, Vec<u8>) {
    let cols = cols.clamp(1, tiles.len().max(1));
    let rows = tiles.len().div_ceil(cols).max(1);
    let w = cols * tile_w + (cols - 1);
    let h = rows * tile_h + (rows - 1);
    let gap = [gap_rgb[0], gap_rgb[1], gap_rgb[2], 0xFF];
    let mut out: Vec<u8> = gap.iter().copied().cycle().take(w * h * 4).collect();
    for (i, tile) in tiles.iter().enumerate() {
        let (ox, oy) = ((i % cols) * (tile_w + 1), (i / cols) * (tile_h + 1));
        for y in 0..tile_h {
            let src = &tile[y * tile_w * 4..(y + 1) * tile_w * 4];
            let dst = ((oy + y) * w + ox) * 4;
            out[dst..dst + tile_w * 4].copy_from_slice(src);
        }
    }
    (w, h, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adler_known_vector() {
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn png_structure() {
        let png = encode_rgba(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
    }

    #[test]
    fn sheet_layout() {
        let a = [1u8; 4 * 4];
        let (w, h, px) = contact_sheet(2, 2, 2, &[&a, &a, &a], [0, 0, 0]);
        assert_eq!((w, h), (5, 5));
        assert_eq!(px.len(), 5 * 5 * 4);
        assert_eq!(px[0], 1);
        assert_eq!(px[2 * 4], 0); // separator column
    }
}
