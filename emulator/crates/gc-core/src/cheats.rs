//! Cartridge-specific, opt-in RAM freezes, applied by
//! [`crate::System::set_cheats`]. Definitions, their file format and the
//! built-in list are in `gc_host::cheats`.

/// Bytes to enforce before each instruction executed from the matching
/// cartridge: `bytes[0]` at `address`, `bytes[1]` at the next address, and so
/// on (a number the game keeps in several bytes, such as decimal digits).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cheat {
    pub id: String,
    pub name: String,
    pub cart_crc: u32,
    pub cart_size: usize,
    pub address: u16,
    pub bytes: Vec<u8>,
}

impl Cheat {
    /// Each address the cheat freezes and its byte, or `None` when the bytes
    /// are empty or run outside on-chip RAM (0080-03FF) or extended RAM
    /// (E000-FFFF).
    pub fn writes(&self) -> Option<impl Iterator<Item = (u16, u8)> + '_> {
        let len = u16::try_from(self.bytes.len()).ok()?;
        let last = self.address.checked_add(len.checked_sub(1)?)?;
        let in_ram = |a: u16| (0x0080..=0x03ff).contains(&a) || a >= 0xe000;
        let same_region = (self.address <= 0x03ff) == (last <= 0x03ff);
        (in_ram(self.address) && in_ram(last) && same_region).then(|| {
            (self.address..=last).zip(self.bytes.iter().copied())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cheat(address: u16, bytes: &[u8]) -> Cheat {
        Cheat {
            id: "t".into(),
            name: "T".into(),
            cart_crc: 0,
            cart_size: 0x8000,
            address,
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn writes_cover_each_byte_within_one_ram_region() {
        let writes: Vec<_> = cheat(0x0208, &[0, 0, 1]).writes().unwrap().collect();
        assert_eq!(writes, [(0x0208, 0), (0x0209, 0), (0x020A, 1)]);
        assert!(cheat(0xFFFF, &[1]).writes().is_some());
        for (address, bytes) in [
            (0x0080, &[][..]),
            (0x007F, &[1][..]),
            (0x03FF, &[1, 2][..]),
            (0xDFFF, &[1, 2][..]),
            (0xFFFF, &[1, 2][..]),
        ] {
            assert!(cheat(address, bytes).writes().is_none(), "{address:04X}");
        }
    }
}
