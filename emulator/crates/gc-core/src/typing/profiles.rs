//! Keyboard profiles for cartridges with on-screen keyboards.
//!
//! Cells were found by tapping each one and watching what the cart typed;
//! probes are region CRCs printed by `gc-cli run --probe X,Y,W,H`.

use super::{Probe, Profile, Screen};

const fn probe(x: u8, y: u8, w: u8, h: u8, crc: u32) -> Probe {
    Probe { x, y, w, h, crc }
}

pub static PROFILES: &[Profile] = &[INTERNET];

// Game.com Internet (71-529): the terminal's keyboard, opened with Ky in the
// bar along the bottom. Keys are 1/12 of the screen wide, so one key in each
// row spans two of the 13 cells. CAP is a caps lock (lit when on) for letters
// only; Sy swaps in a symbols page one row lower, and Sy again closes the
// keyboard. Enter sends CR and closes the keyboard. The bar (and its arrows,
// which send ESC [ D/C/A/B, and Enter) shows whether or not the keyboard is open.
const INTERNET_BAR: Probe = probe(96, 145, 34, 14, 0x296A_E3B8);
const INTERNET_DIGITS: Probe = probe(0, 81, 48, 14, 0x4F19_C857);
const INTERNET_CAP_ON: Probe = probe(184, 97, 15, 14, 0xA10B_0FAE);
const INTERNET_SYMBOLS: Probe = probe(0, 97, 48, 14, 0x29F5_70C6);
const INTERNET_BAR_KEYS: (u8, &str) = (9, "←→↑↓\0\0\0\0\0\0\n");
const INTERNET_KY: (u8, u8) = (6, 9);
const INTERNET_SY: (u8, u8) = (7, 9);
const INTERNET_CAP: (u8, u8) = (11, 6);

const INTERNET: Profile = Profile {
    name: "Game.com Internet",
    cart_crc: 0x7E72_1A84,
    cart_size: 0x40000,
    press_frames: 6,
    gap_frames: 8,
    settle_frames: 32,
    screens: &[
        Screen {
            name: "upper case",
            detect: &[INTERNET_BAR, INTERNET_DIGITS, INTERNET_CAP_ON],
            rows: &[
                (5, "1234567890@\x08\x08"),
                (6, "QWERTYUIOP="),
                (7, "ASDFGHJKL:;  "),
                (8, "ZXCVBNM?,./\t\t"),
                INTERNET_BAR_KEYS,
            ],
            links: &[
                ("lower case", INTERNET_CAP),
                ("symbols", INTERNET_SY),
            ],
        },
        Screen {
            name: "lower case",
            detect: &[INTERNET_BAR, INTERNET_DIGITS],
            rows: &[
                (5, "1234567890@\x08\x08"),
                (6, "qwertyuiop="),
                (7, "asdfghjkl:;  "),
                (8, "zxcvbnm?,./\t\t"),
                INTERNET_BAR_KEYS,
            ],
            links: &[
                ("upper case", INTERNET_CAP),
                ("symbols", INTERNET_SY),
            ],
        },
        Screen {
            name: "symbols",
            detect: &[INTERNET_BAR, INTERNET_SYMBOLS],
            rows: &[
                (6, "~!@#$%^&*()\x08\x08"),
                (7, "`_-+={}[]:;\t\t"),
                (8, "\"'<>,./?|\\   "),
                INTERNET_BAR_KEYS,
            ],
            links: &[("closed", INTERNET_SY)],
        },
        Screen {
            name: "closed",
            detect: &[INTERNET_BAR],
            rows: &[INTERNET_BAR_KEYS],
            links: &[("lower case", INTERNET_KY)],
        },
        // Phone number entry (Connect To Delphi and the phone book): a digit
        // row along the bottom ending in BS, and Ok to keep the number.
        Screen {
            name: "dial keypad",
            detect: &[probe(0, 145, 48, 14, 0x4F19_C857)],
            rows: &[
                (5, "\0\0\0\0\0\0\0\0\0\0\n"),
                (9, "1234567890\x08\x08\x08"),
            ],
            links: &[],
        },
    ],
};
