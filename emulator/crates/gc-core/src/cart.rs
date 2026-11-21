//! Cartridge image loading, normalisation and header parsing.
//!
//! Normalisation mirrors MAME so that bank arithmetic is identical:
//! every image becomes a 2 MiB buffer, 1.8 MiB images are loaded at offset
//! 0x40000, and smaller images are mirrored upwards.

use std::fmt;
use std::path::Path;

use crate::crc32::crc32;

pub const CART_SPACE: usize = 0x20_0000;
pub const VALID_SIZES: [usize; 6] = [0x8000, 0x4_0000, 0x8_0000, 0x10_0000, 0x1C_0000, 0x20_0000];
pub const HEADER_MAGIC: &[u8; 9] = b"TigerDMGC";
pub const HEADER_LEN: usize = 0x20;
/// Offsets (in the normalised image) where a header has been observed.
pub const HEADER_OFFSETS: [usize; 2] = [0x0, 0x4_0000];

#[derive(Debug)]
pub enum CartError {
    Io(std::io::Error),
    BadSize(usize),
}

impl fmt::Display for CartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CartError::Io(e) => write!(f, "{e}"),
            CartError::BadSize(n) => write!(
                f,
                "unsupported cartridge size {n} bytes (expected 32K, 256K, 512K, 1M, 1.75M or 2M)"
            ),
        }
    }
}

impl std::error::Error for CartError {}

/// Parsed cartridge header. Fields other than `title`/`game_id` are tentative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CartHeader {
    /// Offset of the header within the normalised 2 MiB image.
    pub offset: usize,
    pub raw: [u8; HEADER_LEN],
    pub title: String,
    pub game_id: u16,
}

impl CartHeader {
    fn parse(image: &[u8], offset: usize) -> Option<Self> {
        let raw: [u8; HEADER_LEN] = image.get(offset..offset + HEADER_LEN)?.try_into().ok()?;
        if &raw[5..14] != HEADER_MAGIC {
            return None;
        }
        let title = raw[0x11..0x1A]
            .iter()
            .map(|&b| {
                if (0x20..0x7F).contains(&b) {
                    b as char
                } else {
                    '.'
                }
            })
            .collect::<String>()
            .trim_end()
            .to_owned();
        Some(CartHeader {
            offset,
            raw,
            title,
            game_id: u16::from_be_bytes([raw[0x1A], raw[0x1B]]),
        })
    }

    /// Tentative: byte 0 appears to scale with ROM size in 128 KiB units.
    pub fn size_code(&self) -> u8 {
        self.raw[0]
    }
    /// Tentative: byte 1 may be the MMU bank of the entry point.
    pub fn entry_bank(&self) -> u8 {
        self.raw[1]
    }
    /// Tentative: bytes 2-3 may be the big-endian entry address.
    pub fn entry_addr(&self) -> u16 {
        u16::from_be_bytes([self.raw[2], self.raw[3]])
    }
    /// Tentative: bytes 0x0E-0x10 look like icon bank and x/y position.
    pub fn icon(&self) -> (u8, u8, u8) {
        (self.raw[0x0E], self.raw[0x0F], self.raw[0x10])
    }
    /// Tentative: likely a checksum/security byte.
    pub fn security_byte(&self) -> u8 {
        self.raw[0x1C]
    }
}

#[derive(Clone)]
pub struct Cart {
    /// Always exactly `CART_SPACE` bytes.
    pub rom: Box<[u8]>,
    pub file_size: usize,
    pub file_crc: u32,
    pub header: Option<CartHeader>,
}

impl Cart {
    pub fn from_bytes(data: &[u8]) -> Result<Self, CartError> {
        let size = data.len();
        if !VALID_SIZES.contains(&size) {
            return Err(CartError::BadSize(size));
        }
        let mut rom = vec![0u8; CART_SPACE].into_boxed_slice();
        let load_offset = if size == 0x1C_0000 { 0x4_0000 } else { 0 };
        rom[load_offset..load_offset + size].copy_from_slice(data);
        // Mirror upwards exactly like MAME's common_load().
        let mirror = |rom: &mut [u8], half: usize| rom.copy_within(0..half, half);
        if size < 0x01_0000 {
            mirror(&mut rom, 0x00_8000);
        }
        if size < 0x02_0000 {
            mirror(&mut rom, 0x01_0000);
        }
        if size < 0x04_0000 {
            mirror(&mut rom, 0x02_0000);
        }
        if size < 0x08_0000 {
            mirror(&mut rom, 0x04_0000);
        }
        if size < 0x10_0000 {
            mirror(&mut rom, 0x08_0000);
        }
        if size < 0x1C_0000 {
            mirror(&mut rom, 0x10_0000);
        }
        let header = HEADER_OFFSETS
            .iter()
            .find_map(|&o| CartHeader::parse(&rom, o));
        Ok(Cart {
            rom,
            file_size: size,
            file_crc: crc32(data),
            header,
        })
    }

    pub fn load(path: &Path) -> Result<Self, CartError> {
        let data = std::fs::read(path).map_err(CartError::Io)?;
        Self::from_bytes(&data)
    }

    pub fn title(&self) -> &str {
        self.header
            .as_ref()
            .map_or("<no header>", |h| h.title.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_header(title: &[u8; 9]) -> Vec<u8> {
        let mut h = vec![0u8; HEADER_LEN];
        h[0] = 0x04;
        h[1] = 0x40;
        h[2] = 0x40;
        h[3] = 0x20;
        h[5..14].copy_from_slice(HEADER_MAGIC);
        h[0x11..0x1A].copy_from_slice(title);
        h[0x1A] = 0x12;
        h[0x1B] = 0x34;
        h
    }

    #[test]
    fn rejects_bad_size() {
        assert!(matches!(
            Cart::from_bytes(&[0; 1234]),
            Err(CartError::BadSize(1234))
        ));
    }

    #[test]
    fn mirrors_small_image() {
        let mut data = vec![0u8; 0x8000];
        data[..HEADER_LEN].copy_from_slice(&fake_header(b"Lights Ou"));
        data[0x7FFF] = 0xAB;
        let cart = Cart::from_bytes(&data).unwrap();
        assert_eq!(cart.rom.len(), CART_SPACE);
        for k in 0..(CART_SPACE / 0x8000) {
            assert_eq!(cart.rom[k * 0x8000 + 0x7FFF], 0xAB, "mirror {k}");
        }
        let h = cart.header.unwrap();
        assert_eq!(h.offset, 0);
        assert_eq!(h.title, "Lights Ou");
        assert_eq!(h.game_id, 0x1234);
        assert_eq!(h.entry_addr(), 0x4020);
    }

    #[test]
    fn loads_1_75m_at_offset() {
        let mut data = vec![0xFFu8; 0x1C_0000];
        data[..HEADER_LEN].copy_from_slice(&fake_header(b"RESIDENT "));
        let cart = Cart::from_bytes(&data).unwrap();
        assert!(cart.rom[..0x4_0000].iter().all(|&b| b == 0));
        let h = cart.header.unwrap();
        assert_eq!(h.offset, 0x4_0000);
        assert_eq!(h.title, "RESIDENT");
    }
}
