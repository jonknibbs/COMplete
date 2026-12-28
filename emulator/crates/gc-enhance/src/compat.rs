//! Per-game compatibility database, keyed by cartridge CRC-32 and size.
//!
//! It records what is known about each dumped cartridge: how the game paces
//! its updates (and so what overclocking does to it), a recommended CPU speed
//! when one is established, and known issues. Built-in patches stay in
//! [`crate::patches`] (they carry their own default-enabled flag and CPU
//! speed); [`Entry::patches`] lists them for a cartridge.
//!
//! The pacing classes come from `gc-cli profile` page-flip counts at 1× and
//! 2× (`docs/cartridge-survey.md`, "CPU load and frame pacing" and "Frame
//! pacing in gameplay") and from the per-game design notes. Entries hold no ROM data.

use crate::patches;
use gc_core::patches::Patch;
use gc_core::system::OVERCLOCK_STOCK;

/// How a game decides when to run its next update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pacing {
    /// Waits for vblanks or a timer: overclocking adds headroom but does not
    /// change game speed.
    Paced,
    /// Runs the next update as soon as the last one is drawn: overclocking
    /// makes the game play faster than on hardware.
    CpuBound,
    /// Not measured in gameplay yet.
    Unknown,
}

impl Pacing {
    pub fn label(self) -> &'static str {
        match self {
            Pacing::Paced => "paced",
            Pacing::CpuBound => "CPU-bound",
            Pacing::Unknown => "unknown",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub title: &'static str,
    /// CRC-32 and size of the unpatched cartridge file.
    pub cart_crc: u32,
    pub cart_size: usize,
    pub pacing: Pacing,
    /// CPU speed in percent that is known to suit the game, if any. `None`
    /// means stock speed.
    pub overclock: Option<u32>,
    /// Known issues and hints, one sentence each.
    pub notes: &'static [&'static str],
}

impl Entry {
    /// Built-in patches for this cartridge.
    pub fn patches(&self) -> impl Iterator<Item = &'static Patch> {
        patches::for_cart(self.cart_crc, self.cart_size)
    }

    /// The pacing, the recommended speed and the notes, one per line, for
    /// hover text.
    pub fn summary(&self) -> String {
        let mut text = format!("Pacing: {}", self.pacing.label());
        if let Some(percent) = self.overclock {
            text.push_str(&format!(
                "\nRecommended CPU speed: {}x",
                f64::from(percent) / 100.0
            ));
        }
        for note in self.notes {
            text.push('\n');
            text.push_str(note);
        }
        text
    }

    /// A warning for running this game at `percent` CPU speed, or `None` when
    /// that speed is not expected to change how the game plays.
    pub fn overclock_warning(&self, percent: u32) -> Option<String> {
        if percent <= OVERCLOCK_STOCK || Some(percent) == self.overclock {
            return None;
        }
        let x = f64::from(percent) / 100.0;
        match self.pacing {
            Pacing::CpuBound => Some(format!(
                "{} updates once per loop, so at {x}x it plays faster than on hardware",
                self.title
            )),
            Pacing::Unknown => Some(format!(
                "{}'s pacing has not been measured; at {x}x it may play faster than on hardware",
                self.title
            )),
            Pacing::Paced => None,
        }
    }
}

const MIB: usize = 0x10_0000;
const KIB: usize = 0x400;

/// The database. Titles match `docs/cartridge-survey.md`.
pub static ENTRIES: &[Entry] = &[
    Entry {
        title: "Batman and Robin",
        cart_crc: 0xB336_E530,
        cart_size: 2 * MIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &[
            "Gameplay waits for a BIOS software timer and runs about 21 updates/s on hardware.",
            "The high-refresh enhancement covers every stage; menus and the crosshair stages run at stock speed.",
        ],
    },
    Entry {
        title: "CastleVania - Symphony of the Night (Prototype)",
        cart_crc: 0xEEC4_E8E3,
        cart_size: 2 * MIB,
        pacing: Pacing::Paced,
        overclock: Some(150),
        notes: &[
            "Unreleased prototype.",
            "Gameplay runs about 17 updates/s (every 3-4 vblanks) at 1x to 4x.",
            "With DMA timing the first stage drops to about 13 updates/s at 1x; 1.5x keeps it at 17.",
            "The lower room past the corridor drop is a dead end, most likely unfinished in the prototype.",
        ],
    },
    Entry {
        title: "Centipede",
        cart_crc: 0x1A04_1FF0,
        cart_size: 256 * KIB,
        pacing: Pacing::CpuBound,
        overclock: None,
        notes: &[],
    },
    Entry {
        title: "Duke Nukem 3D",
        cart_crc: 0x8845_68D1,
        cart_size: 2 * MIB,
        pacing: Pacing::Paced,
        overclock: Some(200),
        notes: &[
            "Gameplay updates on a 20 Hz timer at 1x to 4x; draws in place without page flips.",
            "With DMA timing at 1x its sample player takes about half the processor, so in a fight most updates come late (about 12 a second); 2x holds the timer's pace.",
            "The performance patch (on by default) sets 2x, shortens the pauses on a hit, a door and a weapon change, and keeps quick button presses the game would miss.",
            "The HUD text flashes as it is redrawn each update; the no-flicker patch (on by default) hides it.",
            "Sound effects cut voice lines short and pause the music; optional patches keep voices playing and (emulator only) the music running under them.",
        ],
    },
    Entry {
        title: "Fighters MegaMix",
        cart_crc: 0x061E_943F,
        cart_size: 2 * MIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &[
            "Fights run about 22 updates/s at 1x to 4x; the fight clock keeps real time.",
            "The round timer patch (on by default) slows the clock to hardware speed during busy fighting, as lost timer interrupts do on the console.",
        ],
    },
    Entry {
        title: "Frogger",
        cart_crc: 0x10E4_C5CD,
        cart_size: MIB,
        pacing: Pacing::CpuBound,
        overclock: None,
        notes: &[
            "Gameplay runs about 58 updates/s with DMA timing; the vblank-gate patch makes it an even 60.",
        ],
    },
    Entry {
        title: "Game.com Internet",
        cart_crc: 0x7E72_1A84,
        cart_size: 256 * KIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &["Needs a modem: CLI --modem, scenario modem = true (mock online service)."],
    },
    Entry {
        title: "Henry",
        cart_crc: 0x75D3_C8D8,
        cart_size: MIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &[
            "On your turn, tap HENRY (top right) to hear and see the clue; the tiles take taps after that.",
            "Board animations keep the same timing at 1x to 4x.",
        ],
    },
    Entry {
        title: "Indy 500",
        cart_crc: 0x845E_D281,
        cart_size: MIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &[
            "Races run 10 updates/s (every sixth vblank) at 1x to 4x.",
        ],
    },
    Entry {
        title: "Jeopardy!",
        cart_crc: 0x8C51_2912,
        cart_size: MIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &[],
    },
    Entry {
        title: "Lights Out",
        cart_crc: 0x496E_FA62,
        cart_size: 32 * KIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &["The board redraw flickers on stock hardware; the no-flicker patch hides it."],
    },
    Entry {
        title: "Lost World, The - Jurassic Park",
        cart_crc: 0xB422_C5F8,
        cart_size: 2 * MIB,
        pacing: Pacing::CpuBound,
        overclock: None,
        notes: &[
            "Gameplay runs about 29 updates/s at 1x, 44 at 1.5x and 54 at 2x.",
        ],
    },
    Entry {
        title: "Monopoly",
        cart_crc: 0xD6A6_5A07,
        cart_size: 2 * MIB,
        pacing: Pacing::CpuBound,
        overclock: None,
        notes: &[],
    },
    Entry {
        title: "Mortal Kombat Trilogy",
        cart_crc: 0x7289_3A77,
        cart_size: 1792 * KIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &["The fight clock keeps real time at 1x to 4x."],
    },
    Entry {
        title: "Quiz Wiz - Cyber Trivia",
        cart_crc: 0x0E01_8F6A,
        cart_size: MIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &[
            "The question timer keeps real time at 1x to 4x.",
        ],
    },
    Entry {
        title: "Resident Evil 2",
        cart_crc: 0x4F09_457D,
        cart_size: 1792 * KIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &["Gameplay runs about 18 updates/s (one every three vblanks) at 1x."],
    },
    Entry {
        title: "Scrabble",
        cart_crc: 0x4D4A_D909,
        cart_size: 2 * MIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &[],
    },
    Entry {
        title: "Sonic Jam",
        cart_crc: 0x8B4A_63F9,
        cart_size: 2 * MIB,
        pacing: Pacing::CpuBound,
        overclock: None,
        notes: &[
            "Runs about 10-12 updates/s on hardware; overclocking alone makes it play too fast.",
        ],
    },
    Entry {
        title: "Tiger Casino",
        cart_crc: 0xBA69_8142,
        cart_size: 1792 * KIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &[],
    },
    Entry {
        title: "Tiger Web Link",
        cart_crc: 0x4C13_E65B,
        cart_size: 256 * KIB,
        pacing: Pacing::CpuBound,
        overclock: None,
        notes: &[
            "Talks to a PC over the link port: CLI --link-send, scenario link_send.",
            "Its linking animation runs once per loop: 2x as fast at 2x CPU, 4x at 4x.",
        ],
    },
    Entry {
        title: "Wheel of Fortune",
        cart_crc: 0x0483_47A0,
        cart_size: 512 * KIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &[
            "A wheel spin lasts the same time at 1x to 4x.",
        ],
    },
    Entry {
        title: "Wheel of Fortune 2",
        cart_crc: 0xB91E_2E32,
        cart_size: 512 * KIB,
        pacing: Pacing::Paced,
        overclock: None,
        notes: &[
            "A wheel spin lasts the same time at 1x to 4x.",
        ],
    },
    Entry {
        title: "Williams Arcade Classics",
        cart_crc: 0xF894_065D,
        cart_size: MIB,
        pacing: Pacing::CpuBound,
        overclock: None,
        notes: &[
            "Five games. Defender, Defender II, Joust and Sinistar update on a BIOS timer, but some sequences (Defender's explosions, hyperspace, wave clear) run once per pass and shorten when overclocked.",
            "Robotron moves the player once per pass: overclocking makes the player faster and stops the robots while walking. Use the robotron-timed-walk patch (3x) instead of a plain overclock; robotron-hud-skip also cuts each render's cost by skipping unchanged HUD redraws.",
            "60 fps patches: defender-high-refresh (4x), joust-high-refresh (3x), sinistar-high-refresh (5x), robotron-high-refresh (4x: sprites glide between grid cells, walking as robotron-timed-walk); see williams-arcade-classics-design.md.",
        ],
    },
];

/// The entry for an unpatched cartridge file.
pub fn lookup(cart_crc: u32, cart_size: usize) -> Option<&'static Entry> {
    ENTRIES
        .iter()
        .find(|e| e.cart_crc == cart_crc && e.cart_size == cart_size)
}

/// `cart`'s entry (by its unpatched image).
pub fn for_cart(cart: &gc_core::Cart) -> Option<&'static Entry> {
    lookup(cart.original_crc, cart.file_size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn entries_are_unique() {
        let mut seen = HashSet::new();
        for e in ENTRIES {
            assert!(seen.insert((e.cart_crc, e.cart_size)), "{} listed twice", e.title);
        }
    }

    #[test]
    fn every_patched_cart_has_an_entry() {
        for p in patches::PATCHES {
            if p.game == "Test" {
                continue;
            }
            let e = lookup(p.cart_crc, p.cart_size)
                .unwrap_or_else(|| panic!("no compat entry for {}", p.id));
            assert_eq!(e.title.split(" (").next(), Some(p.game), "{}", p.id);
            assert!(e.patches().any(|q| q.id == p.id));
        }
    }

    #[test]
    fn overclock_warnings_follow_pacing() {
        let sonic = lookup(0x8B4A_63F9, 2 * MIB).unwrap();
        assert!(sonic.overclock_warning(OVERCLOCK_STOCK).is_none());
        assert!(sonic.overclock_warning(200).unwrap().contains("2x"));
        let re2 = lookup(0x4F09_457D, 1792 * KIB).unwrap();
        assert!(re2.overclock_warning(400).is_none());
        // Measured in gameplay: Indy 500 keeps its pace, The Lost World does not.
        let indy = lookup(0x845E_D281, MIB).unwrap();
        assert!(indy.overclock_warning(400).is_none());
        let lost_world = lookup(0xB422_C5F8, 2 * MIB).unwrap();
        assert!(lost_world.overclock_warning(200).unwrap().contains("faster"));
        assert!(lookup(0, 0).is_none());
        // Henry was measured from its game board; CastleVania's recommended speed
        // raises no warning.
        let henry = lookup(0x75D3_C8D8, MIB).unwrap();
        assert!(henry.overclock_warning(400).is_none());
        let castlevania = lookup(0xEEC4_E8E3, 2 * MIB).unwrap();
        assert!(castlevania.overclock_warning(150).is_none());
        assert!(castlevania.summary().contains("Recommended CPU speed: 1.5x"));
    }

    #[test]
    fn recommended_speeds_only_for_paced_games() {
        // Overclocking a CPU-bound or unmeasured game makes it play faster than
        // on hardware, so only a paced game can have a recommended speed.
        for e in ENTRIES {
            if let Some(percent) = e.overclock {
                assert_eq!(e.pacing, Pacing::Paced, "{}", e.title);
                assert!(percent > OVERCLOCK_STOCK, "{}", e.title);
            }
        }
    }
}
