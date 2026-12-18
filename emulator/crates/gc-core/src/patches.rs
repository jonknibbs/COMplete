//! The patch mechanism: what a per-game patch can contain and how it is
//! applied. The built-in table of patches names games, so it lives outside
//! the core (`gc_enhance::patches`). Patches are never applied unless
//! explicitly enabled.
//!
//! A patch is bound to one cartridge image by file size and CRC-32 and may
//! contain three kinds of change:
//!
//! - [`RomEdit`]s replace bytes in the in-memory copy of the cartridge. Every
//!   edit lists the bytes it expects, and the patch is refused if they differ.
//!   The patched image gets its own CRC-32, so save states made with it are
//!   kept apart from states of the original image.
//! - [`DisplayHold`]s are presentation-only: while the game is inside a given
//!   routine, the emulator keeps showing the last completed frame instead of
//!   a half-drawn one. Emulated machine state is unaffected.
//! - An `enhancement` names a [`crate::enhance::Enhancement`] (built outside
//!   the core) that the cartridge turns on: a colour treatment, or (with
//!   `runtime` set) a change to how the game runs, such as Sonic Jam's
//!   physics. These work only in this emulator.
//!
//! The ROM file on disk is never modified, and ROM bytes are never distributed
//! here: only offsets, expected bytes and replacements.

use std::fmt;

/// Replace `original` with `patched` at a file offset of the cartridge image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RomEdit {
    pub offset: usize,
    pub original: &'static [u8],
    pub patched: &'static [u8],
}

/// Keep the last completed frame on screen while a routine runs.
///
/// The hold starts when the CPU is about to execute `entry` with the MMU
/// value `mmu` mapping that address's 8 KiB window into the patched
/// cartridge, and ends when the stack pointer rises above its value at entry
/// (the routine has returned). The routine must be entered by a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayHold {
    pub mmu: u8,
    pub entry: u16,
}

/// A held frame is shown for at most this many vblanks, so that a routine
/// that never returns cannot freeze the display.
pub const MAX_HELD_FRAMES: u64 = 4;

#[derive(Debug, PartialEq, Eq)]
pub struct Patch {
    /// Stable identifier, e.g. `lights-out/no-flicker`.
    pub id: &'static str,
    pub game: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// CRC-32 and size of the unpatched cartridge file this patch targets.
    pub cart_crc: u32,
    pub cart_size: usize,
    pub default_enabled: bool,
    pub experimental: bool,
    pub rom_edits: &'static [RomEdit],
    pub display_holds: &'static [DisplayHold],
    /// Id of the [`crate::enhance::Enhancement`] this patch turns on.
    pub enhancement: Option<&'static str>,
    /// Its enhancement changes how the game runs, not only what is shown.
    pub runtime: bool,
    /// CPU speed (overclock percentage) the patch needs, overriding the
    /// configured speed while it is enabled.
    pub overclock: Option<u32>,
}

impl Patch {
    pub fn applies_to(&self, cart_crc: u32, cart_size: usize) -> bool {
        self.cart_crc == cart_crc && self.cart_size == cart_size
    }

    /// Whether enabling or disabling the patch changes ROM bytes (and so the
    /// cartridge CRC), which needs a power cycle to take effect safely.
    pub fn changes_rom(&self) -> bool {
        !self.rom_edits.is_empty()
    }

    /// Checks that the patch is well formed on its own (it does not look at a
    /// cartridge image): a valid cartridge size, at least one change, ROM
    /// edits of matching length inside the image that do not overlap each
    /// other, display holds in the cartridge window, and a supported speed.
    pub fn check(&self) -> Result<(), String> {
        let id = self.id;
        if id.is_empty() {
            return Err("a patch has an empty id".to_owned());
        }
        if !crate::cart::VALID_SIZES.contains(&self.cart_size) {
            return Err(format!(
                "patch '{id}': {:X} is not a cartridge size",
                self.cart_size
            ));
        }
        if self.rom_edits.is_empty()
            && self.display_holds.is_empty()
            && self.enhancement.is_none()
            && self.overclock.is_none()
        {
            return Err(format!("patch '{id}' changes nothing"));
        }
        let mut spans: Vec<(usize, usize)> = Vec::with_capacity(self.rom_edits.len());
        for edit in self.rom_edits {
            if edit.original.is_empty() || edit.original.len() != edit.patched.len() {
                return Err(format!(
                    "patch '{id}': the edit at offset {:X} must replace {} bytes with as many",
                    edit.offset,
                    edit.original.len()
                ));
            }
            let end = edit.offset + edit.original.len();
            if end > self.cart_size {
                return Err(format!(
                    "patch '{id}' edits offset {:X}, past the end of the image",
                    edit.offset
                ));
            }
            if let Some(&(start, _)) = spans.iter().find(|&&(s, e)| edit.offset < e && s < end) {
                return Err(format!(
                    "patch '{id}': the edits at offsets {start:X} and {:X} overlap",
                    edit.offset
                ));
            }
            spans.push((edit.offset, end));
        }
        for hold in self.display_holds {
            if !(0x2000..0xA000).contains(&hold.entry) || hold.mmu < 0x20 {
                return Err(format!(
                    "patch '{id}': display hold {:02X}:{:04X} is not in a cartridge bank \
                     (entry 2000-9FFF, MMU value 20 or above)",
                    hold.mmu, hold.entry
                ));
            }
        }
        if let Some(percent) = self.overclock {
            let range = crate::system::OVERCLOCK_MIN..=crate::system::OVERCLOCK_MAX;
            if !range.contains(&percent) {
                return Err(format!(
                    "patch '{id}': overclock {percent}% is outside {}-{}%",
                    range.start(),
                    range.end()
                ));
            }
        }
        Ok(())
    }
}


#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchError {
    Unknown(String),
    WrongCart {
        id: &'static str,
        expected_crc: u32,
        expected_size: usize,
        crc: u32,
        size: usize,
    },
    OutOfRange {
        id: &'static str,
        offset: usize,
    },
    BytesMismatch {
        id: &'static str,
        offset: usize,
        expected: Vec<u8>,
        found: Vec<u8>,
    },
    Conflict {
        first: &'static str,
        second: &'static str,
        offset: usize,
    },
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatchError::Unknown(id) => write!(f, "unknown patch '{id}'"),
            PatchError::WrongCart {
                id,
                expected_crc,
                expected_size,
                crc,
                size,
            } => write!(
                f,
                "patch '{id}' is for the {} KiB cartridge with CRC32 {expected_crc:08X}, \
                 not this {} KiB cartridge with CRC32 {crc:08X}",
                expected_size / 1024,
                size / 1024
            ),
            PatchError::OutOfRange { id, offset } => {
                write!(
                    f,
                    "patch '{id}' edits offset {offset:X}, past the end of the image"
                )
            }
            PatchError::BytesMismatch {
                id,
                offset,
                expected,
                found,
            } => write!(
                f,
                "patch '{id}' expected {} at offset {offset:X} but found {}; not applied",
                crate::hex::spaced(expected),
                crate::hex::spaced(found)
            ),
            PatchError::Conflict {
                first,
                second,
                offset,
            } => write!(
                f,
                "patches '{first}' and '{second}' both edit offset {offset:X}"
            ),
        }
    }
}

impl std::error::Error for PatchError {}

/// Applies the ROM edits of `patches` to an unpatched cartridge file image.
///
/// Patches are applied in the given order and duplicates are ignored. The
/// built-in table (`gc_enhance::patches`) hands them out in a fixed order.
/// Two patches may edit the same byte only if they write the same value
/// (a patch that needs another's fix can carry the same edit).
pub(crate) fn apply(
    data: &mut [u8],
    crc: u32,
    patches: &[&'static Patch],
) -> Result<Vec<&'static Patch>, PatchError> {
    let mut ordered: Vec<&'static Patch> = Vec::with_capacity(patches.len());
    for &patch in patches {
        if !ordered.iter().any(|p| p.id == patch.id) {
            ordered.push(patch);
        }
    }
    // Edited offset -> (patch that first edited it, value it writes).
    let mut owner: std::collections::HashMap<usize, (&'static str, u8)> =
        std::collections::HashMap::new();
    for patch in &ordered {
        if !patch.applies_to(crc, data.len()) {
            return Err(PatchError::WrongCart {
                id: patch.id,
                expected_crc: patch.cart_crc,
                expected_size: patch.cart_size,
                crc,
                size: data.len(),
            });
        }
        for edit in patch.rom_edits {
            let end = edit.offset + edit.original.len().max(edit.patched.len());
            if end > data.len() || edit.original.len() != edit.patched.len() {
                return Err(PatchError::OutOfRange {
                    id: patch.id,
                    offset: edit.offset,
                });
            }
            let range = edit.offset..end;
            let clash = range.clone().find_map(|i| {
                let &(first, value) = owner.get(&i)?;
                (value != edit.patched[i - edit.offset]).then_some((first, i))
            });
            if let Some((first, offset)) = clash {
                return Err(PatchError::Conflict {
                    first,
                    second: patch.id,
                    offset,
                });
            }
            if data[range.clone()] != *edit.original {
                return Err(PatchError::BytesMismatch {
                    id: patch.id,
                    offset: edit.offset,
                    expected: edit.original.to_vec(),
                    found: data[range].to_vec(),
                });
            }
            for i in range {
                owner
                    .entry(i)
                    .or_insert((patch.id, edit.patched[i - edit.offset]));
            }
        }
    }
    for patch in &ordered {
        for edit in patch.rom_edits {
            data[edit.offset..edit.offset + edit.patched.len()].copy_from_slice(edit.patched);
        }
    }
    Ok(ordered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crc32::crc32;

    fn leaked(patch: Patch) -> &'static Patch {
        Box::leak(Box::new(patch))
    }

    fn test_patch(id: &'static str, crc: u32, edits: &'static [RomEdit]) -> &'static Patch {
        leaked(Patch {
            id,
            game: "Test",
            name: id,
            description: "",
            cart_crc: crc,
            cart_size: 0x8000,
            default_enabled: false,
            experimental: false,
            rom_edits: edits,
            display_holds: &[],
            enhancement: None,
            runtime: false,
            overclock: None,
        })
    }

    #[test]
    fn verifies_cart_bytes_and_conflicts() {
        let mut data = vec![0u8; 0x8000];
        data[0x100] = 0xAA;
        let crc = crc32(&data);
        let ok = test_patch(
            "t/ok",
            crc,
            &[RomEdit {
                offset: 0x100,
                original: &[0xAA],
                patched: &[0xBB],
            }],
        );
        let mismatch = test_patch(
            "t/mismatch",
            crc,
            &[RomEdit {
                offset: 0x200,
                original: &[0x01],
                patched: &[0x02],
            }],
        );
        let overlap = test_patch(
            "t/overlap",
            crc,
            &[RomEdit {
                offset: 0xFF,
                original: &[0x00, 0xAA],
                patched: &[0x00, 0xCC],
            }],
        );

        let mut copy = data.clone();
        assert!(matches!(
            apply(&mut copy, crc ^ 1, &[ok]),
            Err(PatchError::WrongCart { .. })
        ));
        assert_eq!(copy, data, "a refused patch must not change the image");
        assert!(matches!(
            apply(&mut copy, crc, &[ok, mismatch]),
            Err(PatchError::BytesMismatch { offset: 0x200, .. })
        ));
        assert_eq!(copy, data);
        assert!(matches!(
            apply(&mut copy, crc, &[ok, overlap]),
            Err(PatchError::Conflict { offset: 0x100, .. })
        ));
        assert_eq!(copy, data);
        assert_eq!(apply(&mut copy, crc, &[ok, ok]).unwrap().len(), 1);
        assert_eq!(copy[0x100], 0xBB);
    }

    #[test]
    fn patches_may_share_an_identical_edit() {
        let mut data = vec![0u8; 0x8000];
        data[0x100] = 0xAA;
        let crc = crc32(&data);
        let fix = test_patch(
            "t/fix",
            crc,
            &[RomEdit {
                offset: 0x100,
                original: &[0xAA],
                patched: &[0xBB],
            }],
        );
        // Carries the fix's edit inside a longer one.
        let needs_fix = test_patch(
            "t/needs-fix",
            crc,
            &[RomEdit {
                offset: 0xFF,
                original: &[0x00, 0xAA, 0x00],
                patched: &[0x11, 0xBB, 0x22],
            }],
        );
        for order in [[fix, needs_fix], [needs_fix, fix]] {
            let mut copy = data.clone();
            assert_eq!(apply(&mut copy, crc, &order).unwrap().len(), 2);
            assert_eq!(copy[0xFF..0x102], [0x11, 0xBB, 0x22]);
        }
    }
}
