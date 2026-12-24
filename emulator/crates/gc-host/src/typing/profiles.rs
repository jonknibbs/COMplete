//! Keyboard profiles for cartridges with on-screen keyboards.
//!
//! Cells were found by tapping each one and watching what the cart typed;
//! probes are region CRCs printed by `gc-cli run --probe X,Y,W,H`.

use super::{Probe, Profile, Screen};

const fn probe(x: u8, y: u8, w: u8, h: u8, crc: u32) -> Probe {
    Probe { x, y, w, h, crc }
}

pub static PROFILES: &[Profile] = &[
    INTERNET,
    WHEEL_OF_FORTUNE,
    WHEEL_OF_FORTUNE_2,
    JEOPARDY,
    QUIZ_WIZ,
    BIOS_PHONE_BOOK,
    BIOS_CALCULATOR,
    OPEN_BIOS,
    OPEN_BIOS_CALCULATOR,
];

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
    stable_frames: 4,
    ignored: "",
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
            links: &[("lower case", INTERNET_CAP), ("symbols", INTERNET_SY)],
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
            links: &[("upper case", INTERNET_CAP), ("symbols", INTERNET_SY)],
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
            rows: &[(5, "\0\0\0\0\0\0\0\0\0\0\n"), (9, "1234567890\x08\x08\x08")],
            links: &[],
        },
    ],
};

// Wheel of Fortune (71-523) and Wheel of Fortune 2 (71-527): the puzzle
// board's keyboard, always on screen below SPIN/BUY/SOLVE (or the solve
// timer); hidden while the wheel spins. Letters guess after a spin or fill
// the board when solving; capitals only, and the board skips word gaps
// itself. CLEAR (cells 7-8 of the bottom row) wipes the whole answer, so it
// is not Backspace. PUZZLE/ENTER spans cells 9-12.
const WHEEL_SCREENS: &[Screen] = &[Screen {
    name: "puzzle board",
    detect: &[probe(132, 145, 66, 14, 0xEDA6_4154)],
    rows: &[(7, "QWERTYUIOP"), (8, "ASDFGHJKL"), (9, "ZXCVBNM\0\0\n")],
    links: &[],
}];

const WHEEL_OF_FORTUNE: Profile = Profile {
    name: "Wheel of Fortune",
    cart_crc: 0x0483_47A0,
    cart_size: 0x80000,
    press_frames: 6,
    gap_frames: 8,
    settle_frames: 32,
    stable_frames: 4,
    ignored: " ",
    screens: WHEEL_SCREENS,
};

const WHEEL_OF_FORTUNE_2: Profile = Profile {
    name: "Wheel of Fortune 2",
    cart_crc: 0xB91E_2E32,
    ..WHEEL_OF_FORTUNE
};

// Jeopardy! (71-726). Sign-in: an 8x7 block of letters (A-Z then a-z) with
// <- and END; names stop at five letters. Answers: after BUZZ-IN (typing on a
// clue taps it), a QWERTY keyboard that starts in capitals. CAP toggles lower
// case but nothing on screen shows which is on, so the profile only types
// capitals (answers are not case sensitive); # swaps in digits and
// & " ' , . - (KY goes back). The game writes "WHAT IS" and the closing "?"
// itself, so a typed "?" is dropped. Some keys stay lit after a press, so
// the answer pages are told apart by regions no key covers: the ENTER label
// and, on the numbers page, the blank strip above the digits.
const JEOPARDY_NUMBERS: (u8, u8) = (9, 8);
const JEOPARDY_ENTER: Probe = probe(150, 147, 44, 10, 0x38A5_75B2);

const JEOPARDY: Profile = Profile {
    name: "Jeopardy!",
    cart_crc: 0x8C51_2912,
    cart_size: 0x100000,
    press_frames: 10,
    gap_frames: 16,
    settle_frames: 32,
    stable_frames: 4,
    ignored: "?",
    screens: &[
        Screen {
            name: "sign in",
            detect: &[probe(30, 4, 140, 12, 0x65DE_68FE)],
            rows: &[
                (2, "ABCDEFGH"),
                (3, "IJKLMNOP"),
                (4, "QRSTUVWX"),
                (5, "YZabcdef"),
                (6, "ghijklmn"),
                (7, "opqrstuv"),
                (8, "wxyz\x08\x08\n\n"),
            ],
            links: &[],
        },
        Screen {
            name: "answer numbers",
            detect: &[JEOPARDY_ENTER, probe(0, 113, 200, 14, 0x8246_4856)],
            rows: &[(8, "1234567890   "), (9, "&\"',.-\0\0\x08\0\n\n\n")],
            links: &[("answer capitals", (6, 9))],
        },
        Screen {
            name: "answer capitals",
            detect: &[JEOPARDY_ENTER],
            rows: &[
                (7, "QWERTYUIOP   "),
                (8, "ASDFGHJKL\0\x08\x08\x08"),
                (9, "\0\0ZXCVBNM\n\n\n\n"),
            ],
            links: &[("answer numbers", JEOPARDY_NUMBERS)],
        },
        Screen {
            name: "clue",
            detect: &[probe(64, 113, 72, 14, 0x4741_CF42)],
            rows: &[],
            links: &[("answer capitals", (6, 7))],
        },
    ],
};

// Quiz Wiz (71-524): the answer bar under each question. A-D pick an answer
// (the answer is highlighted) and ENTER confirms it; ENTER is ignored for
// about 40 frames after a pick, hence the long gap.
const QUIZ_WIZ: Profile = Profile {
    name: "Quiz Wiz",
    cart_crc: 0x0E01_8F6A,
    cart_size: 0x100000,
    press_frames: 10,
    gap_frames: 40,
    settle_frames: 32,
    stable_frames: 4,
    ignored: "",
    screens: &[Screen {
        name: "answer bar",
        detect: &[probe(140, 147, 55, 10, 0x7D94_69B5)],
        rows: &[(9, "ABCD\0\n\n\n")],
        links: &[],
    }],
};

// BIOS Phone Book, while a record is being edited (after NEW or EDIT): the
// same 12-key Tiger layout as the Internet cart. Typing starts in capitals;
// CAP is a caps lock and stays lit while on. The arrow key at the start of
// the bottom row is a one-shot shift for the symbols on the number and
// punctuation keys; it stays lit until the next key. The key at the end of
// the bottom row moves to the next line.
const PHONE_BOOK_SAVE: Probe = probe(170, 147, 28, 10, 0x10B2_F90F);
const PHONE_BOOK_CAP: (u8, u8) = (11, 6);
const PHONE_BOOK_SHIFT: (u8, u8) = (0, 8);

const BIOS_PHONE_BOOK: Profile = Profile {
    name: "Phone Book",
    cart_crc: 0,
    cart_size: 0,
    press_frames: 10,
    gap_frames: 16,
    settle_frames: 32,
    stable_frames: 4,
    ignored: "",
    screens: &[
        Screen {
            name: "phone book shift",
            detect: &[PHONE_BOOK_SAVE, probe(0, 129, 15, 14, 0xA38D_9580)],
            rows: &[
                (5, "!@#$%^&*()_"),
                (6, "\0\0\0\0\0\0\0\0\0\0+"),
                (7, "\0\0\0\0\0\0\0\0\0:\""),
                (8, "\0\0\0\0\0\0\0\0<>?"),
            ],
            links: &[("phone book capitals", PHONE_BOOK_SHIFT)],
        },
        Screen {
            name: "phone book capitals",
            detect: &[PHONE_BOOK_SAVE, probe(184, 97, 15, 14, 0x81D5_8DCA)],
            rows: &[
                (5, "1234567890-\x08\x08"),
                (6, "QWERTYUIOP="),
                (7, "ASDFGHJKL;'  "),
                (8, "\0ZXCVBNM,./\n\n"),
            ],
            links: &[
                ("phone book lower case", PHONE_BOOK_CAP),
                ("phone book shift", PHONE_BOOK_SHIFT),
            ],
        },
        Screen {
            name: "phone book lower case",
            detect: &[PHONE_BOOK_SAVE, probe(184, 97, 15, 14, 0x70FE_19F4)],
            rows: &[
                (5, "1234567890-\x08\x08"),
                (6, "qwertyuiop="),
                (7, "asdfghjkl;'  "),
                (8, "\0zxcvbnm,./\n\n"),
            ],
            links: &[
                ("phone book capitals", PHONE_BOOK_CAP),
                ("phone book shift", PHONE_BOOK_SHIFT),
            ],
        },
    ],
};

// BIOS Calculator: a 5x5 keypad whose keys each cover two cells. "c" is
// C/AC, Enter is "=", and "*" or "x" multiply.
const BIOS_CALCULATOR: Profile = Profile {
    name: "Calculator",
    cart_crc: 0,
    cart_size: 0,
    press_frames: 10,
    gap_frames: 16,
    settle_frames: 32,
    stable_frames: 4,
    ignored: " ",
    screens: &[Screen {
        name: "calculator",
        detect: &[probe(20, 64, 60, 10, 0x2AB2_A8B0)],
        rows: &[
            (5, concat!("\0\0\0", "778899//")),
            (6, concat!("\0%\0", "445566**")),
            (7, concat!("\0\0\0", "112233--")),
            (8, concat!("\0c\0", "00..==++")),
            // Second characters for the same keys.
            (6, "\0\0\0\0\0\0\0\0\0x"),
            (8, "\0\0\0\0\0\0\0\n"),
        ],
        links: &[],
    }],
};

// The COMplete open BIOS (demo/): the name editor (Settings, Your name) and
// the keyboard its Terminal and Board share. Both are 4 rows of 13 keys on
// touch rows 6-9, with the key that changes case or shift at the bottom left.
// That key is drawn inverted while the D-pad's highlight is on it (a touch
// moves the highlight there in the name editor), so each state has two looks.
const OPEN_NAME_TITLE: Probe = probe(0, 0, 80, 16, 0x6905_0804);
const OPEN_CASE_KEY: (u8, u8) = (0, 9);

const fn open_corner_key(crc: u32) -> Probe {
    probe(0, 144, 15, 16, crc)
}

// OK, which saves the name, is Enter.
const OPEN_NAME_SYMBOLS: (u8, &str) = (9, "\0 !?&+'@#*/\x08\n");
const OPEN_NAME_CAPITALS: Screen = Screen {
    name: "name capitals",
    detect: &[OPEN_NAME_TITLE, open_corner_key(0x3DCF_FC2C)],
    rows: &[
        (6, "ABCDEFGHIJKLM"),
        (7, "NOPQRSTUVWXYZ"),
        (8, "0123456789-._"),
        OPEN_NAME_SYMBOLS,
    ],
    links: &[("name small letters", OPEN_CASE_KEY)],
};
const OPEN_NAME_SMALL: Screen = Screen {
    name: "name small letters",
    detect: &[OPEN_NAME_TITLE, open_corner_key(0xCE84_F021)],
    rows: &[
        (6, "abcdefghijklm"),
        (7, "nopqrstuvwxyz"),
        (8, "0123456789-._"),
        OPEN_NAME_SYMBOLS,
    ],
    links: &[("name capitals", OPEN_CASE_KEY)],
};

// SH shifts the next key only. RT (Enter) sends the post on the Board.
const OPEN_KEYS: Screen = Screen {
    name: "keyboard",
    detect: &[open_corner_key(0x1F96_CDCD)],
    rows: &[
        (6, "1234567890-=\x08"),
        (7, "qwertyuiop@./"),
        (8, "asdfghjkl:;'\n"),
        (9, "\0zxcvbnm,?!  "),
    ],
    links: &[("shifted keyboard", OPEN_CASE_KEY)],
};
const OPEN_KEYS_SHIFTED: Screen = Screen {
    name: "shifted keyboard",
    detect: &[open_corner_key(0x957F_6E15)],
    rows: &[
        (6, "!\"#$%^&*()_+\x08"),
        (7, "QWERTYUIOP[]\\"),
        (8, "ASDFGHJKL<>|\n"),
        (9, "\0ZXCVBNM~`-  "),
    ],
    links: &[("keyboard", OPEN_CASE_KEY)],
};

const OPEN_BIOS: Profile = Profile {
    name: "COMplete BIOS",
    cart_crc: 0,
    cart_size: 0,
    press_frames: 6,
    gap_frames: 10,
    settle_frames: 20,
    stable_frames: 4,
    ignored: "",
    screens: &[
        OPEN_NAME_CAPITALS,
        Screen {
            detect: &[OPEN_NAME_TITLE, open_corner_key(0x7B35_09C9)],
            ..OPEN_NAME_CAPITALS
        },
        OPEN_NAME_SMALL,
        Screen {
            detect: &[OPEN_NAME_TITLE, open_corner_key(0x46D2_1792)],
            ..OPEN_NAME_SMALL
        },
        OPEN_KEYS,
        Screen {
            detect: &[open_corner_key(0x3F87_6A0B)],
            ..OPEN_KEYS
        },
        OPEN_KEYS_SHIFTED,
        Screen {
            detect: &[open_corner_key(0xFD92_031F)],
            ..OPEN_KEYS_SHIFTED
        },
        // The Terminal with its keyboard hidden: a touch anywhere shows it.
        Screen {
            name: "Terminal",
            detect: &[probe(0, 0, 60, 8, 0x2329_07AD)],
            rows: &[],
            links: &[("keyboard", (6, 5))],
        },
    ],
};

// The open BIOS's Calculator: 5 columns of keys, with gaps between the
// digits, the operations and C, CE, DEL (Backspace) and "=" (also Enter).
// "c" is C, "e" is CE and "~" changes the sign.
const OPEN_BIOS_CALCULATOR: Profile = Profile {
    name: "Calculator",
    ignored: " ",
    screens: &[Screen {
        name: "calculator",
        detect: &[probe(0, 0, 80, 16, 0xB9E6_59A5)],
        rows: &[
            (5, "778899\0//\0ccc"),
            (6, "445566\0**\0eee"),
            (7, "112233\0--\0\x08\x08\x08"),
            (8, "00..~~\0++\0==="),
            // Second characters for the same keys.
            (6, "\0\0\0\0\0\0\0x"),
            (8, "\0\0\0\0\0\0\0\0\0\0\n"),
        ],
        links: &[],
    }],
    ..OPEN_BIOS
};
