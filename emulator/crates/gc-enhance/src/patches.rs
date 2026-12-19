//! The built-in per-game patches (ROM edits, display holds and the
//! enhancements of this crate they turn on), and [`PatchSet`], which adds the
//! patches a frontend loads from definition files (`gc_host::patch_defs`). The mechanism,
//! [`Patch`] and [`Cart::with_patches`], is in `gc_core::patches`.

use gc_core::Cart;
use gc_core::patches::{DisplayHold, Patch, PatchError, RomEdit};

/// Duke Nukem 3D's end-of-sample fix: 20:49F6 bset r0,#0 and 20:49FB
/// bset r0,#1 become bset r1,#0 and bset r1,#1, so the tone bits land in
/// r1, the value 20:49FD writes to SGC. The music-under-samples patch
/// carries the same edits, since it needs them.
const MUSIC_RESUME_EDITS: &[RomEdit] = &[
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
        id: "duke-nukem-3d/no-flicker",
        game: "Duke Nukem 3D",
        name: "Hide HUD redraw flicker",
        description: "The game redraws the whole picture on the visible LCD \
            page every update, wiping the status bar and printing its text \
            again one letter at a time, so the weapon name and counters \
            flash blank or half-written. This holds the previous frame on \
            screen while the per-update draw routine (20:4389) runs. \
            Display-only: game logic and timing are unchanged.",
        cart_crc: 0x8845_68D1,
        cart_size: 0x20_0000,
        default_enabled: true,
        experimental: false,
        rom_edits: &[],
        display_holds: &[DisplayHold {
            mmu: 0x20,
            entry: 0x4389,
        }],
        enhancement: None,
        runtime: false,
        overclock: None,
    },
    Patch {
        id: "duke-nukem-3d/touch-aim",
        game: "Duke Nukem 3D",
        name: "Touch-screen aiming",
        description: "Fire by touching the screen: the left third shoots \
            left (C), the middle ahead (A) and the right third right (B), \
            repeating while the stylus is held. Only during gameplay, which \
            ignores the touch screen; menus and pause take taps as usual. \
            The pad buttons still work.",
        cart_crc: 0x8845_68D1,
        cart_size: 0x20_0000,
        default_enabled: true,
        experimental: false,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some(crate::duke::touch_aim::ID),
        runtime: true,
        overclock: None,
    },
    Patch {
        id: "duke-nukem-3d/automap",
        game: "Duke Nukem 3D",
        name: "Automap (prototype)",
        description: "Draws a map from what Duke has explored. In play, the \
            top right corner shows the current room or corridor with Duke \
            and its doors (cyan: not visited yet, grey: visited, red: \
            locked, green: level exit). While paused, the screen shows the \
            level map: a dot per room or corridor seen, lines for the doors \
            between them, the start at the bottom; not to scale. Display \
            only. See docs/duke-nukem-3d-design.md.",
        cart_crc: 0x8845_68D1,
        cart_size: 0x20_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some(crate::duke::automap::ID),
        runtime: false,
        overclock: None,
    },
    Patch {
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
    },
    Patch {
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
        rom_edits: MUSIC_RESUME_EDITS,
        display_holds: &[],
        enhancement: None,
        runtime: false,
        overclock: None,
    },
    Patch {
        id: "duke-nukem-3d/music-under-samples",
        game: "Duke Nukem 3D",
        name: "Keep music playing under voices and effects",
        description: "The game pauses its music while a voice or sound effect \
            plays, because the console cannot sound both at once. This \
            keeps the music running (20:493E) and its channels on \
            (20:4999, 20:49C0, plus the music-resume fix), and has the \
            emulator mix the samples over it. Emulator only: on real \
            hardware the samples would go silent.",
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
            MUSIC_RESUME_EDITS[0],
            MUSIC_RESUME_EDITS[1],
        ],
        display_holds: &[],
        enhancement: Some(crate::dac_mix::ID),
        runtime: true,
        overclock: None,
    },
    Patch {
        id: "duke-nukem-3d/overlapping-sounds",
        game: "Duke Nukem 3D",
        name: "Let cut-off sounds finish",
        description: "The console plays one sample at a time, so each new \
            sound stops the one before it mid-word. This has the emulator \
            finish a cut-off sample under the new one, and plays the one \
            sound the game skips while another is playing (ID 03, \
            21:67EE). Emulator only; it cannot be used with the voice \
            priority patch, which drops sounds instead.",
        cart_crc: 0x8845_68D1,
        cart_size: 0x20_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[
            RomEdit {
                // 21:67EE call $4631 (test_busy: carry set when idle) ->
                // setc; nop; nop, so the br nc after it never skips ID 03
                offset: 0x04_27EE,
                original: &[0x49, 0x46, 0x31],
                patched: &[0xFC, 0xFF, 0xFF],
            },
            RomEdit {
                // 20:5104, unchanged: claimed so that the voice priority
                // patch, which writes here, conflicts with this one
                offset: 0x04_1104,
                original: &[0x58, 0x26, 0x28],
                patched: &[0x58, 0x26, 0x28],
            },
        ],
        display_holds: &[],
        enhancement: Some(crate::sample_overlap::ID),
        runtime: true,
        overclock: None,
    },
    Patch {
        id: "fighters-megamix/overlapping-sounds",
        game: "Fighters MegaMix",
        name: "Let cut-off sounds finish",
        description: "The console plays one sample at a time, so each new \
            sound stops the one before it: an attack sound is usually cut \
            by the hit it causes. This has the emulator finish a cut-off \
            sample under the new one. The game is unchanged. Emulator \
            only. See docs/fighters-megamix-design.md.",
        cart_crc: 0x061E_943F,
        cart_size: 0x20_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some(crate::sample_overlap::ID),
        runtime: true,
        overclock: None,
    },
    Patch {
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
    },
    Patch {
        id: "batman-and-robin/high-refresh",
        game: "Batman and Robin",
        name: "60 fps rendering (prototype)",
        description: "Experimental emulator-only prototype: game logic keeps \
            its native rate (about 21 updates/s, set by the game's Timer 1 \
            gate), and the renderer (28:6017) also runs on the passes in \
            between, once per vblank, with its RAM writes undone apart from \
            the page flip. Automatically runs the CPU at 6x; vblank, timers \
            and sound remain at real time. See docs/batman-and-robin-design.md.",
        cart_crc: 0xB336_E530,
        cart_size: 0x20_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some("batman-and-robin/high-refresh"),
        runtime: true,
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
    Patch {
        id: "williams-arcade-classics/defender-high-refresh",
        game: "Williams Arcade Classics",
        name: "Defender and Defender II: 60 fps rendering (prototype)",
        description: "Experimental emulator-only prototype: game logic keeps \
            its native rate (about 20 updates/s, set by the game's BIOS timer \
            gate at 81:6224), and the renderer (81:6B63) also runs on the \
            passes in between, once per vblank, drawing the camera, ship and \
            enemy shots part-way between updates; its RAM writes are undone \
            apart from the page flip, and collisions are skipped. The \
            explosion, hyperspace and wave-clear sequences, which ignore the \
            gate, are held to their stock-speed length. Automatically runs \
            the CPU at 4x; vblank, timers and sound remain at real time. See \
            docs/williams-arcade-classics-design.md.",
        cart_crc: 0xF894_065D,
        cart_size: 0x10_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some("williams-arcade-classics/defender-high-refresh"),
        runtime: true,
        overclock: None,
    },
    Patch {
        id: "williams-arcade-classics/joust-high-refresh",
        game: "Williams Arcade Classics",
        name: "Joust: 60 fps rendering (prototype)",
        description: "Experimental emulator-only prototype: game logic keeps \
            its native rate (about 11.5 updates/s, set by the game's BIOS \
            timer gate at 82:666E), and the render block (82:647A) also runs \
            on the passes in between, once per vblank, drawing every rider \
            carried on along its last step; its RAM writes are undone apart \
            from the page flip. Automatically runs the CPU at 3x; vblank, \
            timers and sound remain at real time. See \
            docs/williams-arcade-classics-design.md.",
        cart_crc: 0xF894_065D,
        cart_size: 0x10_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some("williams-arcade-classics/joust-high-refresh"),
        runtime: true,
        overclock: None,
    },
    Patch {
        id: "williams-arcade-classics/robotron-timed-walk",
        game: "Williams Arcade Classics",
        name: "Robotron: real-time player speed, 3x CPU",
        description: "Robotron moves the player one cell on every main-loop \
            pass while the d-pad is held, so walking speed follows CPU speed, \
            and each step's sound resets the BIOS timer divider, which stops \
            the robots and shots while you walk once the CPU is overclocked. \
            This moves the player only on passes that carry a shot tick (a \
            BIOS timer, nominally 20 a second; about 14 cells a second while \
            walking, inside the 12-17 estimated for hardware), through a \
            17-byte stub in free space at 85:7AA0, and runs the CPU at 3x so \
            crowded waves no longer slow down. Experimental; see \
            docs/williams-arcade-classics-design.md.",
        cart_crc: 0xF894_065D,
        cart_size: 0x10_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[
            RomEdit {
                // 85:654E bbc $D8,#5,$657F (no move) -> jmp $7AA0
                offset: 0x0A54E,
                original: &[0x85, 0xD8, 0x2E],
                patched: &[0x98, 0x7A, 0xA0],
            },
            RomEdit {
                // 7AA0 bbs $D8,#5,$7AA6 / jmp $657F       no move requested
                // 7AA6 bbs $D8,#0,$7AAE / bclr $D8,#5 / jmp $657F   no shot tick
                // 7AAE jmp $6551                          step (or turn)
                offset: 0x0BAA0,
                original: &[0xFF; 17],
                patched: &[
                    0x8D, 0xD8, 0x03, 0x98, 0x65, 0x7F, 0x88, 0xD8, 0x05, 0xA5, 0xD8, 0x98,
                    0x65, 0x7F, 0x98, 0x65, 0x51,
                ],
            },
        ],
        display_holds: &[],
        enhancement: None,
        runtime: false,
        overclock: Some(300),
    },
    Patch {
        id: "williams-arcade-classics/sinistar-high-refresh",
        game: "Williams Arcade Classics",
        name: "Sinistar: 60 fps rendering (prototype)",
        description: "Experimental emulator-only prototype: game logic keeps \
            its native rate (about 20 updates/s, set by the game's BIOS \
            timer gate at 84:7E35), and the render (84:6DF1) also runs on the \
            passes in between, once per vblank. Things move only on every \
            second update, so each frame is drawn at its place in that \
            two-update motion: the game's own renders still run (they hold \
            the collision checks) but are not shown. Stars and planetoids \
            scroll on smoothly; enemies, crystals and Sinistar show the scroll \
            at once and their own movement one step late, so they never \
            overshoot a turn. Its RAM writes are undone apart from the page \
            flip. Automatically runs the CPU at 5x; \
            vblank, timers and sound remain at real time. See \
            docs/williams-arcade-classics-design.md.",
        cart_crc: 0xF894_065D,
        cart_size: 0x10_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some("williams-arcade-classics/sinistar-high-refresh"),
        runtime: true,
        overclock: None,
    },
    Patch {
        id: "williams-arcade-classics/robotron-high-refresh",
        game: "Williams Arcade Classics",
        name: "Robotron: 2084: 60 fps presentation (prototype)",
        description: "Experimental emulator-only prototype: the game keeps \
            its 8 px grid and its logic, and each sprite slides to its new \
            cell over its own step interval instead of jumping there, so the \
            player, shots and robots move smoothly. An extra draw of the \
            playfield (85:7189, without the borders and HUD) runs once per \
            vblank while something is sliding; its RAM writes are undone. \
            The player walks only on shot ticks, as the timed-walk patch \
            does, so the speed holds at any CPU speed, and the HUD is \
            redrawn only when it changes (as robotron-hud-skip). Sprites are \
            shown up to one step behind the game. Automatically runs the CPU at 4x; \
            vblank, timers and sound remain at real time. See \
            docs/williams-arcade-classics-design.md.",
        cart_crc: 0xF894_065D,
        cart_size: 0x10_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some("williams-arcade-classics/robotron-high-refresh"),
        runtime: true,
        overclock: None,
    },
    Patch {
        id: "williams-arcade-classics/robotron-hud-skip",
        game: "Williams Arcade Classics",
        name: "Robotron: 2084: skip unchanged HUD redraws",
        description: "Experimental emulator-only patch: Robotron redraws \
            its HUD (lives and scores) on every render, about 60% of the \
            render's cost early on. This skips it (85:71F5) when nothing it \
            shows has changed since it was last drawn, so the game needs less \
            CPU; the HUD stays on the screen. Any change, anything outside \
            gameplay, and every half second draw it again in full. Shorter \
            passes would make the player walk faster, so the player steps \
            only on shot ticks, as with the timed-walk patch. \
            robotron-high-refresh already includes it. Does not change the \
            CPU speed. See docs/williams-arcade-classics-design.md.",
        cart_crc: 0xF894_065D,
        cart_size: 0x10_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[],
        display_holds: &[],
        enhancement: Some("williams-arcade-classics/robotron-hud-skip"),
        runtime: true,
        overclock: None,
    },
    Patch {
        id: "monopoly/compete-menu",
        game: "Monopoly",
        name: "Unlock the Compete.com link game",
        description: "The cart has a two-console game over a Compete.com \
            cable that the title never opens. This makes START show its \
            ONE game.com / COMPETE.COM menu (state 38 instead of 10 at file \
            offset 404DC), and after CONNECTION SUCCESSFUL goes on to HOW \
            MANY PLAYERS instead of back to the intro (4E143). Its cable \
            check (4E2C4) looks at the lines before its wait runs out, so \
            two consoles choosing COMPETE.COM together no longer both \
            become receivers. Both linked consoles need it. Experimental; \
            see docs/link-play-research.md section 4.3.",
        cart_crc: 0xD6A6_5A07,
        cart_size: 0x20_0000,
        default_enabled: false,
        experimental: true,
        rom_edits: &[
            RomEdit {
                offset: 0x4_04DC,
                original: &[0x58, 0x10, 0xE8],
                patched: &[0x58, 0x38, 0xE8],
            },
            RomEdit {
                offset: 0x4_E143,
                original: &[0x58, 0x0F, 0xE8],
                patched: &[0x58, 0x10, 0xE8],
            },
            // The cable check, once a frame while COMPETE.COM waits (62C4 in
            // bank 27). It counted the wait down before it read the lines, so
            // a console whose wait ran out in the frame the other dropped DTR
            // dropped its own instead of answering, and both became
            // receivers. Reordered in the same 21 bytes: no cable (DSR low)
            // returns 3, the other waiting (CTS low) drops DTR and returns 1
            // (host), and only then the countdown returns 0 (time out, wait
            // as receiver) or 2 (keep waiting).
            RomEdit {
                offset: 0x4_E2C4,
                original: &[
                    0x09, 0xE4, 0xDE, 0x03, 0xC0, 0x00, 0xF8, 0x83, 0x17, 0x0B, 0x8A, 0x17, 0x05,
                    0xA0, 0x17, 0xC0, 0x01, 0xF8, 0xC0, 0x02, 0xF8,
                ],
                patched: &[
                    0x83, 0x17, 0x12, 0x8A, 0x17, 0x05, 0xA0, 0x17, 0xC0, 0x01, 0xF8, 0x09, 0xE4,
                    0xDE, 0x03, 0xC0, 0x00, 0xF8, 0xC0, 0x02, 0xF8,
                ],
            },
        ],
        display_holds: &[],
        enhancement: None,
        runtime: false,
        overclock: None,
    },
];

/// The patches a frontend offers: the built-in table, then patches loaded
/// from definition files (`gc_host::patch_defs`). Each frontend, or each
/// independent job in one process (a `gc-cli check` scenario), owns its own
/// set, so registrations never leak between them. The default set holds only
/// the built-in patches, which are also what the free functions below use.
#[derive(Clone, Debug, Default)]
pub struct PatchSet {
    files: Vec<&'static Patch>,
}

impl PatchSet {
    /// Adds patches loaded from definition files, so that [`Self::find`],
    /// [`Self::resolve`] and [`Self::available`] offer them after the
    /// built-in patches. Each patch is checked with [`Patch::check`].
    ///
    /// An id may not reuse a built-in id. Registering a patch identical to
    /// one already in the set is allowed and returns the existing one, so the
    /// same file can be loaded more than once; a different patch under a
    /// registered id is refused. Nothing is added if any patch is refused.
    /// Returns the set's copies of `patches`, in the same order.
    ///
    /// The copies live for the rest of the process (patches are `'static`
    /// throughout the core), so a long-running frontend should register each
    /// file once, not on every use.
    pub fn register(&mut self, patches: Vec<Patch>) -> Result<Vec<&'static Patch>, String> {
        let mut fresh: Vec<Patch> = Vec::new();
        let ids: Vec<&'static str> = patches.iter().map(|p| p.id).collect();
        for patch in patches {
            patch.check()?;
            if PATCHES.iter().any(|p| p.id == patch.id) {
                return Err(format!(
                    "patch id '{}' is already used by a built-in patch",
                    patch.id
                ));
            }
            if let Some(existing) = self.files.iter().find(|p| p.id == patch.id) {
                if **existing != patch {
                    return Err(format!(
                        "patch id '{}' is already registered with a different definition",
                        patch.id
                    ));
                }
            } else if fresh.iter().any(|p| p.id == patch.id) {
                return Err(format!("patch id '{}' is defined twice", patch.id));
            } else {
                fresh.push(patch);
            }
        }
        self.files
            .extend(fresh.into_iter().map(|p| &*Box::leak(Box::new(p))));
        Ok(ids
            .iter()
            .filter_map(|id| self.files.iter().copied().find(|p| p.id == *id))
            .collect())
    }

    /// Every patch: the built-in table, then file patches in the order they
    /// were registered. This is the order patches are applied in.
    pub fn all(&self) -> Vec<&'static Patch> {
        PATCHES.iter().chain(self.files.iter().copied()).collect()
    }

    pub fn find(&self, id: &str) -> Option<&'static Patch> {
        self.all().into_iter().find(|patch| patch.id == id)
    }

    /// Patches that target an unpatched cartridge with this CRC-32 and size.
    pub fn for_cart(
        &self,
        cart_crc: u32,
        cart_size: usize,
    ) -> impl Iterator<Item = &'static Patch> + use<> {
        self.all()
            .into_iter()
            .filter(move |patch| patch.applies_to(cart_crc, cart_size))
    }

    /// Patches that target `cart` (its unpatched image), enabled or not.
    pub fn available(&self, cart: &Cart) -> impl Iterator<Item = &'static Patch> + use<> {
        self.for_cart(cart.original_crc, cart.file_size)
    }

    /// Looks up patch identifiers, rejecting unknown ones.
    /// The result is in [`Self::all`] order, whatever order the ids came in.
    pub fn resolve<S: AsRef<str>>(&self, ids: &[S]) -> Result<Vec<&'static Patch>, PatchError> {
        let all = self.all();
        if let Some(unknown) = ids
            .iter()
            .find(|id| !all.iter().any(|p| p.id == id.as_ref()))
        {
            return Err(PatchError::Unknown(unknown.as_ref().to_owned()));
        }
        Ok(all
            .into_iter()
            .filter(|patch| ids.iter().any(|id| id.as_ref() == patch.id))
            .collect())
    }
}

/// Whether `patch` is one of the built-in patches (not from a file).
pub fn is_builtin(patch: &Patch) -> bool {
    PATCHES.iter().any(|p| std::ptr::eq(p, patch))
}

/// Every built-in patch, in the order they are applied.
pub fn all() -> Vec<&'static Patch> {
    PatchSet::default().all()
}

/// A built-in patch by id.
pub fn find(id: &str) -> Option<&'static Patch> {
    PATCHES.iter().find(|patch| patch.id == id)
}

/// Built-in patches that target an unpatched cartridge with this CRC-32 and size.
pub fn for_cart(cart_crc: u32, cart_size: usize) -> impl Iterator<Item = &'static Patch> {
    PatchSet::default().for_cart(cart_crc, cart_size)
}

/// Built-in patches that target `cart` (its unpatched image), enabled or not.
pub fn available(cart: &Cart) -> impl Iterator<Item = &'static Patch> + use<> {
    PatchSet::default().available(cart)
}

/// Looks up built-in patch identifiers, rejecting unknown ones.
/// The result is in [`all`] order, whatever order the ids came in.
pub fn resolve<S: AsRef<str>>(ids: &[S]) -> Result<Vec<&'static Patch>, PatchError> {
    PatchSet::default().resolve(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_is_consistent() {
        for (i, patch) in PATCHES.iter().enumerate() {
            assert!(
                PATCHES[..i].iter().all(|p| p.id != patch.id),
                "duplicate id {}",
                patch.id
            );
            patch.check().unwrap();
        }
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

    #[test]
    fn resolve_returns_table_order() {
        let ids = ["lights-out/no-flicker", "lights-out/fast-title"];
        let mut reversed = ids;
        reversed.reverse();
        assert_eq!(resolve(&ids).unwrap(), resolve(&reversed).unwrap());
    }

    fn file_patch(id: &'static str, patched: u8) -> Patch {
        Patch {
            id,
            game: "Lights Out",
            name: "test",
            description: "",
            cart_crc: 0x496E_FA62,
            cart_size: 0x8000,
            default_enabled: false,
            experimental: false,
            rom_edits: Box::leak(Box::new([RomEdit {
                offset: 0x0317,
                original: &[0x78, 0x00, 0x02],
                patched: Box::leak(Box::new([0x78, 0x00, patched])),
            }])),
            display_holds: &[],
            enhancement: None,
            runtime: false,
            overclock: None,
        }
    }

    #[test]
    fn registered_patches_follow_builtins() {
        let mut set = PatchSet::default();
        set.register(vec![file_patch("test-registry/a", 3)])
            .unwrap();
        // The same definition again is accepted; a different one is not.
        set.register(vec![file_patch("test-registry/a", 3)])
            .unwrap();
        assert!(
            set.register(vec![file_patch("test-registry/a", 4)])
                .is_err()
        );
        assert!(
            set.register(vec![file_patch("lights-out/fast-title", 3)])
                .is_err()
        );
        assert!(
            set.register(vec![
                file_patch("test-registry/b", 3),
                file_patch("test-registry/b", 3)
            ])
            .is_err()
        );
        assert!(
            set.find("test-registry/b").is_none(),
            "a refused batch registers nothing"
        );

        let found = set.find("test-registry/a").unwrap();
        assert!(!is_builtin(found));
        assert!(is_builtin(set.find("lights-out/fast-title").unwrap()));
        let order: Vec<_> = set.for_cart(0x496E_FA62, 0x8000).map(|p| p.id).collect();
        let pos = order
            .iter()
            .position(|&id| id == "test-registry/a")
            .unwrap();
        assert!(order[..pos].contains(&"lights-out/fast-title"));
        assert_eq!(
            set.resolve(&["test-registry/a", "lights-out/no-flicker"])
                .unwrap()[1]
                .id,
            "test-registry/a"
        );
    }

    #[test]
    fn sets_are_independent_and_free_functions_see_only_builtins() {
        let mut a = PatchSet::default();
        a.register(vec![file_patch("test-registry/only-a", 3)])
            .unwrap();
        let b = PatchSet::default();
        assert!(b.find("test-registry/only-a").is_none());
        assert!(find("test-registry/only-a").is_none());
        assert_eq!(all().len(), PATCHES.len());
        // The same id may carry a different definition in another set.
        let mut c = PatchSet::default();
        c.register(vec![file_patch("test-registry/only-a", 4)])
            .unwrap();
    }
}
