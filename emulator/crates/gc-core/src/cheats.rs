//! Cartridge-specific, opt-in RAM freezes, applied by
//! [`crate::System::set_cheats`]. Definitions, their file format and the
//! built-in list are in `gc_host::cheats`.

/// A byte to enforce before each instruction executed from the matching cartridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cheat {
    pub id: String,
    pub name: String,
    pub cart_crc: u32,
    pub cart_size: usize,
    pub address: u16,
    pub value: u8,
}
