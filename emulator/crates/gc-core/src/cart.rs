//! Cartridge image loading, normalisation and header parsing.
//!
//! Normalisation mirrors MAME so that bank arithmetic is identical:
//! every image becomes a 2 MiB buffer, 1.8 MiB images are loaded at offset
//! 0x40000, and smaller images are mirrored upwards.

use std::fmt;
use std::path::Path;

use crate::crc32::crc32;
use crate::patches::{self, Patch, PatchError};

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
    /// CRC-32 of the image as emulated, including any patched bytes.
    pub file_crc: u32,
    /// CRC-32 of the unpatched file; equal to `file_crc` without ROM edits.
    pub original_crc: u32,
    pub header: Option<CartHeader>,
    /// Enabled patches, in application order.
    pub patches: Vec<&'static Patch>,
}

fn load_offset(size: usize) -> usize {
    if size == 0x1C_0000 { 0x4_0000 } else { 0 }
}

impl Cart {
    /// Offset in the cartridge file of byte `rom_index` of [`Self::rom`],
    /// folding mirrors; `None` for the unbacked space before a 1.75 MiB image.
    pub fn file_offset(&self, rom_index: usize) -> Option<usize> {
        let start = load_offset(self.file_size);
        if rom_index < start || rom_index >= CART_SPACE || self.file_size == 0 {
            return None;
        }
        Some((rom_index - start) % self.file_size)
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self, CartError> {
        let size = data.len();
        if !VALID_SIZES.contains(&size) {
            return Err(CartError::BadSize(size));
        }
        let mut rom = vec![0u8; CART_SPACE].into_boxed_slice();
        let load_offset = load_offset(size);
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
        let crc = crc32(data);
        Ok(Cart {
            rom,
            file_size: size,
            file_crc: crc,
            original_crc: crc,
            header,
            patches: Vec::new(),
        })
    }

    pub fn load(path: &Path) -> Result<Self, CartError> {
        let data = crate::file::read_capped(path, CART_SPACE as u64).map_err(|e| match e {
            crate::file::ReadError::Io(e) => CartError::Io(e),
            crate::file::ReadError::TooLarge { len, .. } => {
                CartError::BadSize(usize::try_from(len).unwrap_or(usize::MAX))
            }
        })?;
        Self::from_bytes(&data)
    }

    /// The image as emulated, with any patched bytes, in file layout.
    pub fn file_bytes(&self) -> &[u8] {
        let start = load_offset(self.file_size);
        &self.rom[start..start + self.file_size]
    }

    /// The unpatched file image.
    pub fn original_bytes(&self) -> Vec<u8> {
        let mut data = self.file_bytes().to_vec();
        for patch in &self.patches {
            for edit in patch.rom_edits {
                data[edit.offset..edit.offset + edit.original.len()].copy_from_slice(edit.original);
            }
        }
        data
    }

    pub fn has_patch(&self, id: &str) -> bool {
        self.patches.iter().any(|patch| patch.id == id)
    }

    /// A copy of the unpatched cartridge with exactly `patches` enabled.
    ///
    /// Every patch must target this cartridge and every edited byte must
    /// match; otherwise nothing is applied and an error is returned.
    pub fn with_patches(&self, patches: &[&'static Patch]) -> Result<Cart, PatchError> {
        let mut data = self.original_bytes();
        let applied = patches::apply(&mut data, self.original_crc, patches)?;
        let mut cart = Cart::from_bytes(&data).expect("patching preserves the image size");
        cart.original_crc = self.original_crc;
        cart.patches = applied;
        Ok(cart)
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
    fn load_refuses_a_file_larger_than_the_cart_space() {
        let path = std::env::temp_dir().join(format!("gc-core-cart-big-{}.tgc", std::process::id()));
        std::fs::write(&path, vec![0u8; CART_SPACE + 1]).unwrap();
        let result = Cart::load(&path);
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(result, Err(CartError::BadSize(n)) if n == CART_SPACE + 1));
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
        assert_eq!(cart.file_bytes(), &data[..]);
        let h = cart.header.unwrap();
        assert_eq!(h.offset, 0x4_0000);
        assert_eq!(h.title, "RESIDENT");
    }

    #[test]
    fn patches_every_mirror_and_reverts() {
        let mut data = vec![0u8; 0x8000];
        data[..HEADER_LEN].copy_from_slice(&fake_header(b"Lights Ou"));
        data[0x317] = 0x02;
        let cart = Cart::from_bytes(&data).unwrap();
        let patch: &'static Patch = Box::leak(Box::new(Patch {
            id: "test/edit",
            game: "Test",
            name: "Test",
            description: "",
            cart_crc: cart.file_crc,
            cart_size: 0x8000,
            default_enabled: false,
            experimental: false,
            rom_edits: &[crate::patches::RomEdit {
                offset: 0x317,
                original: &[0x02],
                patched: &[0x01],
            }],
            display_holds: &[],
            enhancement: None,
            runtime: false,
            overclock: None,
        }));

        let patched = cart.with_patches(&[patch]).unwrap();
        assert!(patched.has_patch("test/edit"));
        assert_eq!(patched.original_crc, cart.file_crc);
        assert_ne!(patched.file_crc, cart.file_crc);
        for k in 0..(CART_SPACE / 0x8000) {
            assert_eq!(patched.rom[k * 0x8000 + 0x317], 0x01, "mirror {k}");
        }
        assert_eq!(patched.original_bytes(), data);

        let reverted = patched.with_patches(&[]).unwrap();
        assert_eq!(reverted.file_crc, cart.file_crc);
        assert!(reverted.patches.is_empty());
        assert_eq!(reverted.rom, cart.rom);

        // Already patched bytes no longer match, but re-patching starts from the original.
        assert_eq!(
            patched.with_patches(&[patch]).unwrap().file_crc,
            patched.file_crc
        );
    }
}
