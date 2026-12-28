//! Duke Nukem 3D's performance patch. [`super::PATCHES`] lists it in
//! application order; `docs/duke-nukem-3d-design.md` has the measurements.

use gc_core::patches::{Patch, RomEdit};

/// One patch for everything that makes the game stutter: the CPU speed that
/// keeps it on its 20 Hz timer, shorter blocking pauses, and button presses
/// kept until the game next looks at them.
///
/// The press latch uses two RAM bytes the game never writes after the BIOS
/// clears them at start-up: `$01AF` (presses waiting to be used) and `$01B0`
/// (the buttons on the previous pass). The game has no debounce on D (its
/// weapon-change pause was the only thing stopping a held D changing twice),
/// so the patch makes D act once per press. The stubs are in free ROM in bank
/// `20`, past the voice-priority patch's (`5153`-`519F`).
pub(super) const DUKE_PERFORMANCE: Patch = Patch {
    id: "duke-nukem-3d/performance",
    game: "Duke Nukem 3D",
    name: "Smoother play",
    description: "Three fixes in one. The processor runs at 2x: while a \
        sound plays, the game's sample player takes about half of it, so \
        fights dropped from 20 updates a second to about 12; the game is \
        paced by a timer, so it does not run faster than intended. The \
        pauses that stop the whole game are shorter: a hit, a weapon \
        change and each step of opening and walking through a door took \
        a third of a second, and now take about a tenth to a sixth. And \
        a quick press is kept until the game next reads the buttons (it \
        looks only a few times a second), so short taps are no longer \
        lost; D changes weapon once per press. In fights this plays \
        quicker than the console. Save states made without the patch need \
        it switched off. See docs/duke-nukem-3d-design.md.",
    cart_crc: 0x8845_68D1,
    cart_size: 0x20_0000,
    default_enabled: true,
    experimental: false,
    rom_edits: &[
        RomEdit {
            // 20:418E gameplay pass: call $6057 (read buttons) -> call $51C6
            offset: 0x04_018E,
            original: &[0x49, 0x60, 0x57],
            patched: &[0x49, 0x51, 0xC6],
        },
        RomEdit {
            // 20:41E4 the pistol's early fire check: inc $DA; bclr $CD,#7
            // -> call $5200; nop
            offset: 0x04_01E4,
            original: &[0x08, 0xDA, 0xA7, 0xCD],
            patched: &[0x49, 0x52, 0x00, 0xFF],
        },
        RomEdit {
            // 20:414A level start: mov $DA,#0 -> call $51F0 (drop kept presses)
            offset: 0x04_014A,
            original: &[0x58, 0x00, 0xDA],
            patched: &[0x49, 0x51, 0xF0],
        },
        RomEdit {
            // 20:41EF player update: mov $DA,#0 -> call $5220
            offset: 0x04_01EF,
            original: &[0x58, 0x00, 0xDA],
            patched: &[0x49, 0x52, 0x20],
        },
        RomEdit {
            // 20:4374 back from pause, the exit dialog or the sound screen:
            // mov $DA,#0 -> call $51F0 (drop kept presses)
            offset: 0x04_0374,
            original: &[0x58, 0x00, 0xDA],
            patched: &[0x49, 0x51, 0xF0],
        },
        RomEdit {
            // 20:42C7 hit flash: call $6224 (delay 6 units) -> call $51C0
            offset: 0x04_02C7,
            original: &[0x49, 0x62, 0x24],
            patched: &[0x49, 0x51, 0xC0],
        },
        RomEdit {
            // 20:51C0 movw rr0,#2; jmp $463D (service 51, delay)
            offset: 0x04_11C0,
            original: &[0xFF; 6],
            patched: &[0x78, 0x00, 0x02, 0x98, 0x46, 0x3D],
        },
        RomEdit {
            // 20:51C6 call $6057; then $01AF |= buttons newly down since
            // the last pass ($01B0), and $CD |= $01AF. rr0 and rr2 are kept.
            offset: 0x04_11C6,
            original: &[0xFF; 42],
            patched: &[
                0x49, 0x60, 0x57, 0x1E, 0x00, 0x1E, 0x02, 0xB0, 0xCD, 0x38, 0x88, 0x01,
                0xB0, 0x39, 0x80, 0x01, 0xB0, 0x47, 0x00, 0x01, 0x45, 0x00, 0x01, 0x38,
                0x90, 0x01, 0xAF, 0x46, 0x01, 0x02, 0x39, 0x90, 0x01, 0xAF, 0x46, 0x02,
                0xCD, 0x1F, 0x02, 0x1F, 0x00, 0xF8,
            ],
        },
        RomEdit {
            // 20:51F0 mov $DA,#0; $01AF = 0
            offset: 0x04_11F0,
            original: &[0xFF; 14],
            patched: &[
                0x58, 0x00, 0xDA, 0x0E, 0x00, 0xC0, 0x00, 0x39, 0x80, 0x01, 0xAF, 0x0F,
                0x00, 0xF8,
            ],
        },
        RomEdit {
            // 20:5200 inc $DA; bclr $CD,#7; $01AF &= $8F (the early check
            // uses the fire buttons A, B and C only)
            offset: 0x04_1200,
            original: &[0xFF; 20],
            patched: &[
                0x08, 0xDA, 0xA7, 0xCD, 0x0E, 0x00, 0x38, 0x80, 0x01, 0xAF, 0x55, 0x8F,
                0x00, 0x39, 0x80, 0x01, 0xAF, 0x0F, 0x00, 0xF8,
            ],
        },
        RomEdit {
            // 20:5220 the player update's mov $DA,#0, then D is settled
            // (r0 = buttons held, r1 = kept presses):
            //   D held, not newly pressed, no Up: bclr $CD,#7, so a held D
            //     changes weapon once (with Up it still opens a door);
            //   D kept but no longer held, with Up: bclr $CD,#0 and keep Up
            //     for the next update, so a D tap and an Up press are not
            //     read as the door combination (that needs D held);
            //   otherwise every kept press is used: $01AF = 0.
            offset: 0x04_1220,
            original: &[0xFF; 47],
            patched: &[
                0x58, 0x00, 0xDA, 0x1E, 0x00, 0x38, 0x80, 0x01, 0xB0, 0x38, 0x88, 0x01,
                0xAF, 0x87, 0x00, 0x0A, 0x8F, 0x01, 0x13, 0x88, 0xCD, 0x10, 0xA7, 0xCD,
                0xD8, 0x0C, 0x87, 0x01, 0x09, 0x80, 0xCD, 0x06, 0xA0, 0xCD, 0xC1, 0x01,
                0xD8, 0x02, 0xC1, 0x00, 0x39, 0x88, 0x01, 0xAF, 0x1F, 0x00, 0xF8,
            ],
        },
        RomEdit {
            // 21:6224 the shared delay (door steps and others): 6 units -> 3
            offset: 0x04_2224,
            original: &[0x78, 0x00, 0x06],
            patched: &[0x78, 0x00, 0x03],
        },
        RomEdit {
            // 21:70E3 after a weapon change: delay 6 units -> 2
            offset: 0x04_30E3,
            original: &[0x78, 0x00, 0x06],
            patched: &[0x78, 0x00, 0x02],
        },
    ],
    display_holds: &[],
    enhancement: None,
    runtime: false,
    overclock: Some(200),
};
