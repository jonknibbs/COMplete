//! Optional, per-game patches. They are never applied unless explicitly enabled.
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
}

/// Every built-in patch, in the order they are applied.
pub static PATCHES: &[Patch] = &[
    Patch {
        id: "lights-out/no-flicker",
        game: "Lights Out",
        name: "Hide board redraw flicker",
        description: "The game clears and redraws the whole board on the visible \
            LCD page, so a frame can show the lower rows blank. This holds the \
            previous frame on screen while the board redraw routine (40:55D0) \
            runs. Display-only: game logic and timing are unchanged.",
        cart_crc: 0x496E_FA62,
        cart_size: 0x8000,
        default_enabled: false,
        experimental: false,
        rom_edits: &[],
        display_holds: &[DisplayHold {
            mmu: 0x40,
            entry: 0x55D0,
        }],
        enhancement: None,
        runtime: false,
        overclock: None,
    },
    Patch {
        id: "lights-out/colour",
        game: "Lights Out",
        name: "Colour the puzzle screen",
        description: "Colours verified gameplay screens with red and grey \
            buttons, a grey surround and gold control accents. Ambiguous \
            scenes and incomplete redraws retain the LCD palette. Display-only.",
        cart_crc: 0x496E_FA62,
        cart_size: 0x8000,
        default_enabled: false,
        experimental: false,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some("lights-out/colour"),
        runtime: false,
        overclock: None,
    },
    Patch {
        id: "lights-out/fast-title",
        game: "Lights Out",
        name: "Faster title animation",
        description: "Halves the title animation's timer (ld rr0,2 -> 1 at file \
            offset 0317), doubling its page-flip rate and speed. Experimental; \
            see docs/lights-out-design.md.",
        cart_crc: 0x496E_FA62,
        cart_size: 0x8000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[RomEdit {
            offset: 0x0317,
            original: &[0x78, 0x00, 0x02],
            patched: &[0x78, 0x00, 0x01],
        }],
        display_holds: &[],
        enhancement: None,
        runtime: false,
        overclock: None,
    },
    Patch {
        id: "batman-and-robin/vblank-gate",
        game: "Batman and Robin",
        name: "60 fps update gate",
        description: "The main loop (20:41F7) allows one game update per expiry of \
            a BIOS software timer that the Timer 1 handler counts down every 10th \
            interrupt, capping play at about 21 updates/s even when overclocked \
            (hardware recordings show about 20/s). This \
            replaces that check with a poll of the latched LCDC (vblank) request \
            bit IR0.0, allowing at most one update per vblank. With a CPU \
            overclock of 1.5x or more (2.5x with DMA timing) it runs one \
            update on every vblank (59.7/s). The game advances a fixed step \
            per update, so it then plays about 3x faster than hardware; at 1x \
            it runs about 2x fast with instant DMA, or 1.15x with DMA timing. \
            Experimental; see docs/batman-and-robin-design.md.",
        cart_crc: 0xB336_E530,
        cart_size: 0x20_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[RomEdit {
            // bbs IR0,#0,$4203 / jmp $4296 / bclr IR0,#0 / br $4223
            offset: 0x0401FD,
            original: &[0x38, 0x98, 0x02, 0x1C, 0x00, 0x02, 0x4D, 0x03, 0x02, 0x38],
            patched: &[0x88, 0x12, 0x03, 0x98, 0x42, 0x96, 0xA0, 0x12, 0xD8, 0x1C],
        }],
        display_holds: &[],
        enhancement: None,
        runtime: false,
        overclock: None,
    },
    Patch {
        id: "centipede/two-cart-input",
        game: "Centipede",
        name: "Fix freeze with a second cartridge",
        description: "Centipede reads keys every frame through the BIOS key \
            call (kernel function 2F) and relies on the BIOS's power-on input \
            mode, in which that call returns at once when no key is waiting \
            ($BD bit 2). With two cartridges inserted, the BIOS cartridge \
            chooser switches to the waiting mode and never switches back, so \
            the game halts on GET READY until a button is pressed. This makes \
            the game's key-call wrapper (20:46D7) set $BD bit 2 before each \
            call, through a 9-byte stub in unused bank-0 padding (20:5CB0). \
            With only Centipede inserted, behaviour is unchanged.",
        cart_crc: 0x1A04_1FF0,
        cart_size: 0x4_0000,
        default_enabled: true,
        experimental: false,
        rom_edits: &[
            RomEdit {
                // pushw rr6 / mov r7,... -> jmp $5CB0
                offset: 0x06D7,
                original: &[0x1E, 0x06, 0xC7],
                patched: &[0x98, 0x5C, 0xB0],
            },
            RomEdit {
                // bset $BD,#2 / pushw rr6 / mov r7,#$2F / jmp $20F1
                offset: 0x1CB0,
                original: &[0xFF; 9],
                patched: &[0xAA, 0xBD, 0x1E, 0x06, 0xC7, 0x2F, 0x98, 0x20, 0xF1],
            },
        ],
        display_holds: &[],
        enhancement: None,
        runtime: false,
        overclock: None,
    },
    Patch {
        id: "frogger/vblank-gate",
        game: "Frogger",
        name: "60 fps update gate",
        description: "Frogger has no frame limiter: the main loop (23:6019) \
            runs one game update and page flip per pass as fast as the CPU \
            allows, so play is uneven (with DMA timing some vblanks get two \
            updates and others none) and about 1.6x too fast with instant \
            DMA. This makes the loop's flip call (23:602F) first wait for the \
            latched LCDC (vblank) request bit IR0.0, through an 8-byte stub \
            in unused bank padding (23:7F00), so there is exactly one update \
            per vblank (59.7/s). Runs the CPU at 1.5x while enabled so that \
            every vblank gets an update; game speed then matches stock with \
            DMA timing (about 58 updates/s). Experimental; see \
            docs/frogger-design.md.",
        cart_crc: 0x10E4_C5CD,
        cart_size: 0x10_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[
            RomEdit {
                // main loop 23:602F: call $4553 (page flip) -> call $7F00
                offset: 0x04602F,
                original: &[0x49, 0x45, 0x53],
                patched: &[0x49, 0x7F, 0x00],
            },
            RomEdit {
                // bbc IR0,#0,$7F00 / bclr IR0,#0 / jmp $4553
                offset: 0x047F00,
                original: &[0xFF; 8],
                patched: &[0x80, 0x12, 0xFD, 0xA0, 0x12, 0x98, 0x45, 0x53],
            },
        ],
        display_holds: &[],
        enhancement: None,
        runtime: false,
        overclock: Some(150),
    },
    Patch {
        id: "sonic-jam/physics",
        game: "Sonic Jam",
        name: "Momentum-based physics (prototype)",
        description: "Experimental emulator-only prototype: applies fixed-point \
            ground and air movement hooks and paces gameplay to at least five \
            vblanks per loop. The high-refresh movement patch uses the same \
            hooks and overrides this pacing. It does not modify the ROM and \
            will not work in other emulators or on flash carts. Constants use \
            a provisional 0.5 spatial scale; collision and level compatibility \
            still need playtesting.",
        cart_crc: 0x8B4A_63F9,
        cart_size: 0x20_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some("sonic-jam/physics"),
        runtime: true,
        overclock: None,
    },
    Patch {
        id: "sonic-jam/high-refresh-movement",
        game: "Sonic Jam",
        name: "Higher-refresh movement (prototype)",
        description: "Experimental emulator-only prototype: applies the \
            physics patch's movement hooks with machine-time substeps, paces \
            player and scene animations, and removes page-flip pacing. Logical speed \
            stays separate from fractional movement. The physics patch need \
            not be enabled separately. Original spring/knockback forces and \
            the object dispatcher run at native cadence while drawing stays \
            frequent. Full-game timing and level compatibility remain experimental. \
            Automatically runs the CPU at 8x to target the display refresh rate; \
            disabling the patch restores the configured speed. Vblank, timers \
            and sound remain at real time. See docs/sonic-jam-performance-plan.md.",
        cart_crc: 0x8B4A_63F9,
        cart_size: 0x20_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some("sonic-jam/high-refresh"),
        runtime: true,
        overclock: None,
    },
];

pub fn find(id: &str) -> Option<&'static Patch> {
    PATCHES.iter().find(|patch| patch.id == id)
}

/// Patches that target an unpatched cartridge with this CRC-32 and size.
pub fn for_cart(cart_crc: u32, cart_size: usize) -> impl Iterator<Item = &'static Patch> {
    PATCHES
        .iter()
        .filter(move |patch| patch.applies_to(cart_crc, cart_size))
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
        let hex = |bytes: &[u8]| {
            bytes
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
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
                hex(expected),
                hex(found)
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

/// Looks up patch identifiers, rejecting unknown ones.
pub fn resolve<S: AsRef<str>>(ids: &[S]) -> Result<Vec<&'static Patch>, PatchError> {
    ids.iter()
        .map(|id| find(id.as_ref()).ok_or_else(|| PatchError::Unknown(id.as_ref().to_owned())))
        .collect()
}

/// Applies the ROM edits of `patches` to an unpatched cartridge file image.
///
/// Patches are applied in [`PATCHES`] order and duplicates are ignored, so
/// the result does not depend on the order they were requested in.
pub(crate) fn apply(
    data: &mut [u8],
    crc: u32,
    patches: &[&'static Patch],
) -> Result<Vec<&'static Patch>, PatchError> {
    let mut ordered: Vec<&'static Patch> = PATCHES
        .iter()
        .filter(|known| patches.iter().any(|p| p.id == known.id))
        .collect();
    // Patches built outside the registry (e.g. in tests) keep their given order.
    for patch in patches {
        if !ordered.iter().any(|p| p.id == patch.id) {
            ordered.push(patch);
        }
    }
    let mut owner: Vec<Option<&'static str>> = vec![None; data.len()];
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
            if let Some(pos) = range.clone().find(|&i| owner[i].is_some()) {
                return Err(PatchError::Conflict {
                    first: owner[pos].unwrap(),
                    second: patch.id,
                    offset: pos,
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
            for i in range.clone() {
                owner[i] = Some(patch.id);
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

    #[test]
    fn registry_is_consistent() {
        for (i, patch) in PATCHES.iter().enumerate() {
            assert!(
                PATCHES[..i].iter().all(|p| p.id != patch.id),
                "duplicate id {}",
                patch.id
            );
            assert!(crate::cart::VALID_SIZES.contains(&patch.cart_size));
            assert!(
                !patch.rom_edits.is_empty()
                    || !patch.display_holds.is_empty()
                    || patch.enhancement.is_some()
            );
            for edit in patch.rom_edits {
                assert_eq!(edit.original.len(), edit.patched.len(), "{}", patch.id);
                assert!(edit.offset + edit.original.len() <= patch.cart_size);
            }
            for hold in patch.display_holds {
                assert!((0x2000..0xA000).contains(&hold.entry), "{}", patch.id);
                assert!(hold.mmu >= 0x20, "{} must map the cartridge", patch.id);
            }
        }
    }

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
    fn resolve_rejects_unknown_ids() {
        assert_eq!(
            resolve(&["lights-out/no-flicker"]).unwrap()[0].id,
            "lights-out/no-flicker"
        );
        assert_eq!(
            resolve(&["nope"]).unwrap_err(),
            PatchError::Unknown("nope".to_owned())
        );
    }
}
