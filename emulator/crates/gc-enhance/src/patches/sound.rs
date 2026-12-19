//! The built-in sound patches: voice priority, the music-resume bug fixes,
//! music and sounds together, and overlapping sounds. [`super::PATCHES`] lists
//! them in application order.

use gc_core::patches::{Patch, RomEdit};

/// Duke Nukem 3D's end-of-sample fix: 20:49F6 bset r0,#0 and 20:49FB
/// bset r0,#1 become bset r1,#0 and bset r1,#1, so the tone bits land in
/// r1, the value 20:49FD writes to SGC. The music-under-samples patch
/// carries the same edits, since it needs them.
const DUKE_MUSIC_RESUME_EDITS: &[RomEdit] = &[
    RomEdit {
        offset: 0x04_09F6,
        original: &[0xA8, 0x00],
        patched: &[0xA8, 0x01],
    },
    RomEdit {
        offset: 0x04_09FB,
        original: &[0xA9, 0x00],
        patched: &[0xA9, 0x01],
    },
];

pub(super) const DUKE_VOICE_PRIORITY: Patch = Patch {
    id: "duke-nukem-3d/voice-priority",
    game: "Duke Nukem 3D",
    name: "Keep voice lines playing",
    description: "The game streams one sample at a time, and every new \
        sound stops the one playing, so a pistol shot cuts Duke's lines \
        short. This adds a priority check to the sound request \
        (20:5104): while a sample plays, a request with a lower \
        priority than it is dropped. Voice lines outrank effects; the \
        death cry and the one sound the game waits for always play. \
        Works on real hardware. See docs/duke-nukem-3d-design.md.",
    cart_crc: 0x8845_68D1,
    cart_size: 0x20_0000,
    default_enabled: false,
    experimental: false,
    rom_edits: &[
        RomEdit {
            // 20:5104 mov MMU4,#$26 -> jmp $5153 (the gate)
            offset: 0x04_1104,
            original: &[0x58, 0x26, 0x28],
            patched: &[0x98, 0x51, 0x53],
        },
        RomEdit {
            // 20:5153 (free space): r0 = priority[r1]; if a sample is
            // busy ($A8 bit 0) and r0 < $01AE, jmp $5120 (return
            // without playing); else $01AE = r0, mov MMU4,#$26,
            // jmp $5107.
            offset: 0x04_1153,
            original: &[0xFF; 32],
            patched: &[
                0x00, 0x02, 0xB3, 0x01, 0x38, 0x82, 0x51, 0x80, 0x80, 0xA8, 0x08, 0x38,
                0xA0, 0x01, 0xAE, 0x10, 0x04, 0xD7, 0x0A, 0x39, 0x80, 0x01, 0xAE, 0x58,
                0x26, 0x28, 0x98, 0x51, 0x07, 0x98, 0x51, 0x20,
            ],
        },
        RomEdit {
            // 20:5180 (free space): priority by sound id 00-1F;
            // 1 effect, 3 voice, 4 never dropped (0D, 15).
            offset: 0x04_1180,
            original: &[0xFF; 32],
            patched: &[
                0x01, 0x01, 0x03, 0x01, 0x03, 0x03, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
                0x01, 0x04, 0x03, 0x01, 0x03, 0x03, 0x03, 0x01, 0x01, 0x04, 0x01, 0x03,
                0x03, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
            ],
        },
    ],
    display_holds: &[],
    enhancement: None,
    runtime: false,
    overclock: None,
};

pub(super) const DUKE_MUSIC_RESUME: Patch = Patch {
    id: "duke-nukem-3d/music-resume",
    game: "Duke Nukem 3D",
    name: "Bring the music back after a sound",
    description: "When a voice or sound effect ends, the game means to \
        switch the music channels back on but sets the bits in the \
        wrong register (20:49F6, 20:49FB), so the music stays silent \
        until each channel's next note. This fixes the register. Works \
        on real hardware.",
    cart_crc: 0x8845_68D1,
    cart_size: 0x20_0000,
    default_enabled: false,
    experimental: false,
    rom_edits: DUKE_MUSIC_RESUME_EDITS,
    display_holds: &[],
    enhancement: None,
    runtime: false,
    overclock: None,
};

pub(super) const DUKE_MUSIC_AND_SOUNDS: Patch = Patch {
    id: "duke-nukem-3d/music-under-samples",
    game: "Duke Nukem 3D",
    name: "Music and sounds together",
    description: "The console plays one sound at a time and pauses the \
        music for it, so the music stops for every shot and each new \
        sound cuts off the one before it. This keeps the music running \
        (20:493E) with its channels on (20:4999, 20:49C0, plus the \
        music-resume fix), mixes the voices and effects over it, lets a \
        cut-off sound finish under the new one, and plays the one sound \
        the game skips while another plays (ID 03, 21:67EE). Emulator \
        only: on real hardware the samples would go silent.",
    cart_crc: 0x8845_68D1,
    cart_size: 0x20_0000,
    default_enabled: false,
    experimental: true,
    rom_edits: &[
        RomEdit {
            // 20:493E bbs $A8,#0,$4944 (skip the music tick while a
            // sample plays) -> nop x3
            offset: 0x04_093E,
            original: &[0x88, 0xA8, 0x03],
            patched: &[0xFF, 0xFF, 0xFF],
        },
        RomEdit {
            // 20:4999 mov SGC,#$88 -> or SGC,#$88 (keep the tone bits)
            offset: 0x04_0999,
            original: &[0x58, 0x88, 0x40],
            patched: &[0x56, 0x88, 0x40],
        },
        RomEdit {
            // 20:49C0 mov SGC,#$88 -> or SGC,#$88
            offset: 0x04_09C0,
            original: &[0x58, 0x88, 0x40],
            patched: &[0x56, 0x88, 0x40],
        },
        DUKE_MUSIC_RESUME_EDITS[0],
        DUKE_MUSIC_RESUME_EDITS[1],
        RomEdit {
            // 21:67EE call $4631 (test_busy: carry set when idle) ->
            // setc; nop; nop, so the br nc after it never skips ID 03
            offset: 0x04_27EE,
            original: &[0x49, 0x46, 0x31],
            patched: &[0xFC, 0xFF, 0xFF],
        },
    ],
    display_holds: &[],
    enhancement: Some(crate::music_and_samples::ID),
    runtime: true,
    overclock: None,
};

/// Fighters MegaMix's copy of the same end-of-sample bug (20:555C,
/// 20:5561), fixed the same way.
const FIGHTERS_MEGAMIX_MUSIC_RESUME_EDITS: &[RomEdit] = &[
    RomEdit {
        offset: 0x04_155C,
        original: &[0xA8, 0x00],
        patched: &[0xA8, 0x01],
    },
    RomEdit {
        offset: 0x04_1561,
        original: &[0xA9, 0x00],
        patched: &[0xA9, 0x01],
    },
];

pub(super) const FIGHTERS_MEGAMIX_MUSIC_RESUME: Patch = Patch {
    id: "fighters-megamix/music-resume",
    game: "Fighters MegaMix",
    name: "Bring the music back after a sound",
    description: "When a voice or sound effect ends, the game means to \
        switch the music channels back on but sets the bits in the \
        wrong register (20:555C, 20:5561), so the music stays silent \
        until each channel's next note. This fixes the register. Works \
        on real hardware.",
    cart_crc: 0x061E_943F,
    cart_size: 0x20_0000,
    default_enabled: false,
    experimental: false,
    rom_edits: FIGHTERS_MEGAMIX_MUSIC_RESUME_EDITS,
    display_holds: &[],
    enhancement: None,
    runtime: false,
    overclock: None,
};

pub(super) const FIGHTERS_MEGAMIX_MUSIC_AND_SOUNDS: Patch = Patch {
    id: "fighters-megamix/music-under-samples",
    game: "Fighters MegaMix",
    name: "Music and sounds together",
    description: "The console plays one sound at a time and pauses the \
        music for it, so the music stops for every hit and each new \
        sound cuts off the one before it (an attack sound is usually cut \
        by the hit it causes). This keeps the music running (20:54CA) \
        with its channels on (20:5526, plus the music-resume fix), mixes \
        the voices and effects over it, and lets a cut-off sound finish \
        under the new one. Emulator only: on real hardware the samples \
        would go silent. See docs/fighters-megamix-design.md.",
    cart_crc: 0x061E_943F,
    cart_size: 0x20_0000,
    default_enabled: false,
    experimental: true,
    rom_edits: &[
        RomEdit {
            // 20:54CA bbs $A8,#0,$54D0 (skip the music tick while a
            // sample plays) -> nop x3
            offset: 0x04_14CA,
            original: &[0x88, 0xA8, 0x03],
            patched: &[0xFF, 0xFF, 0xFF],
        },
        RomEdit {
            // 20:5526 mov SGC,#$88 -> or SGC,#$88 (keep the tone bits)
            offset: 0x04_1526,
            original: &[0x58, 0x88, 0x40],
            patched: &[0x56, 0x88, 0x40],
        },
        FIGHTERS_MEGAMIX_MUSIC_RESUME_EDITS[0],
        FIGHTERS_MEGAMIX_MUSIC_RESUME_EDITS[1],
    ],
    display_holds: &[],
    enhancement: Some(crate::music_and_samples::ID),
    runtime: true,
    overclock: None,
};

pub(super) const MKT_OVERLAPPING_SOUNDS: Patch = Patch {
    id: "mortal-kombat-trilogy/overlapping-sounds",
    game: "Mortal Kombat Trilogy",
    name: "Let cut-off sounds finish",
    description: "The console plays one sample at a time, so each new \
        sound stops the one before it. This has the emulator finish a \
        cut-off sample under the new one, and starts the announcer's \
        \"Finish him/her\" and round-won lines on the hit instead of \
        after it (20:4668). Emulator only. See \
        docs/mortal-kombat-trilogy-design.md.",
    cart_crc: 0x7289_3A77,
    cart_size: 0x1C_0000,
    default_enabled: false,
    experimental: true,
    rom_edits: &[RomEdit {
        // 20:4668 call $5E60 (test_busy: carry set when idle) ->
        // setc; nop; nop, so a pending announcer line starts at once
        offset: 0x00_0668,
        original: &[0x49, 0x5E, 0x60],
        patched: &[0xFC, 0xFF, 0xFF],
    }],
    display_holds: &[],
    enhancement: Some(crate::sample_overlap::ID),
    runtime: true,
    overclock: None,
};
