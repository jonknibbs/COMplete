//! Display-only colours for every BIOS-owned screen: the startup intro, the
//! main menu, the built-in applications and their dialogs, and the cartridge
//! loading animation. See `docs/bios-colour-plan.md`.
//!
//! [`crate::presentation`] decides which scene a frame shows; this module
//! holds the BIOS route signatures and turns a classified frame into RGBA.

use crate::crc32::crc32;
use crate::presentation::{BiosColorScene, LOGO_PALETTE, MENU_PALETTES, menu_icon_region};
use crate::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

const FRAMEBUFFER_SIZE: usize = SCREEN_WIDTH * SCREEN_HEIGHT;
const ANCHOR_BLOCK_SIZE: usize = 8;
type Palette = [[u8; 3]; 5];
type AnchorBlock = (usize, usize, u32);

/// Which code produced a presented frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FrameOwner {
    /// Not tracked, as for bare framebuffers and pre-version-6 save states.
    /// Only the exact menu and logo signatures are coloured.
    #[default]
    Unknown,
    /// The BIOS has not yet handed control to a cartridge.
    Bios,
    /// A cartridge has been launched; the BIOS colour treatment is off.
    Cartridge,
}

/// Cartridge-owned frames this soon after launch may keep columns of the last
/// BIOS frame (the cartridge title wipes in over the loading scene).
pub const LAUNCH_CARRY_FRAMES: u32 = 60;

/// Intro frames (sphere, starburst, flying TIGER, logo) are mostly pen 0.
const INTRO_DARK_MIN_PERCENT: usize = 70;

// 8x8 blocks that are constant across every captured variant of one
// application (cursor moves, typed text, sub-screens and the Exit dialog) and
// never appear at the same position in another BIOS screen.
const APP_ANCHOR_MIN_MATCHES: usize = 10;

const PHONE_BOOK_ANCHORS: [AnchorBlock; 16] = [
    (0, 96, 0xC670_40FB),
    (184, 120, 0xD6A9_F7ED),
    (40, 128, 0xF0FC_C7F2),
    (88, 128, 0x4995_63EB),
    (144, 128, 0x0E72_A1F5),
    (24, 136, 0x33C7_4ED9),
    (80, 136, 0x466A_6212),
    (136, 136, 0xE352_C7EA),
    (8, 144, 0x90B1_63B6),
    (64, 144, 0x8EC4_CF8B),
    (120, 144, 0x0E80_B01E),
    (176, 144, 0xA197_B814),
    (32, 152, 0x0F5A_792A),
    (80, 152, 0x0F01_40AE),
    (136, 152, 0xA807_46F9),
    (192, 152, 0xC2A6_A8BB),
];

const CALENDAR_ANCHORS: [AnchorBlock; 16] = [
    (8, 0, 0x008F_0C48),
    (24, 8, 0x5589_76CA),
    (168, 8, 0x5589_76CA),
    (16, 16, 0xFF09_9AA1),
    (48, 16, 0x1C01_B1B8),
    (80, 16, 0x1020_3390),
    (112, 16, 0xCA79_F856),
    (144, 16, 0x79E8_AE84),
    (176, 16, 0x5D56_723A),
    (8, 32, 0xEC94_158F),
    (8, 48, 0xEC94_158F),
    (8, 64, 0xEC94_158F),
    (184, 72, 0xD3A8_2092),
    (184, 88, 0xD3A8_2092),
    (184, 104, 0xD3A8_2092),
    (184, 120, 0x1F84_C985),
];

const CALCULATOR_ANCHORS: [AnchorBlock; 16] = [
    (8, 8, 0x476F_E466),
    (88, 8, 0x5A87_700E),
    (168, 8, 0xDF47_624F),
    (16, 24, 0xC6BD_92F3),
    (40, 32, 0x32F2_C413),
    (120, 32, 0x32F2_C413),
    (24, 128, 0xA52E_7C13),
    (104, 128, 0x55B2_DCE7),
    (176, 128, 0x954C_7E38),
    (72, 136, 0x6A65_8AF6),
    (152, 136, 0x6D54_F0F6),
    (48, 144, 0xBEB8_BDE9),
    (128, 144, 0xBEB8_BDE9),
    (24, 152, 0x1E7D_326F),
    (104, 152, 0x1E7D_326F),
    (184, 152, 0x49DC_02F8),
];

const HIGH_SCORE_ANCHORS: [AnchorBlock; 16] = [
    (0, 0, 0x8C8C_F9A3),
    (24, 0, 0x0D1C_B6F9),
    (56, 0, 0x95BD_7B6F),
    (80, 0, 0x93B6_11C3),
    (104, 0, 0xFBA7_6F9B),
    (128, 0, 0x6832_B3C4),
    (160, 0, 0x95BD_7B6F),
    (184, 0, 0x95BD_7B6F),
    (8, 8, 0x11F7_DEBB),
    (32, 8, 0xDBD2_2FD9),
    (64, 8, 0x1078_867F),
    (88, 8, 0x74B6_7C3E),
    (112, 8, 0x174D_BCD5),
    (136, 8, 0xDBD2_2FD9),
    (168, 8, 0xDBD2_2FD9),
    (192, 8, 0xDFDB_031E),
];

const SOLITAIRE_ANCHORS: [AnchorBlock; 16] = [
    (72, 8, 0x80C6_0C4B),
    (136, 8, 0x3585_48CE),
    (160, 8, 0x2601_4377),
    (192, 8, 0x9A33_0A53),
    (16, 16, 0x404E_9715),
    (48, 16, 0x404E_9715),
    (72, 16, 0x404E_9715),
    (104, 16, 0x404E_9715),
    (128, 16, 0x404E_9715),
    (160, 16, 0x15E1_48E9),
    (184, 16, 0x404E_9715),
    (24, 24, 0x3585_48CE),
    (96, 24, 0x3585_48CE),
    (128, 24, 0x8ABC_4A7D),
    (152, 24, 0x3585_48CE),
    (184, 24, 0x8ABC_4A7D),
];

const APP_ROUTES: [(BiosColorScene, &[AnchorBlock]); 5] = [
    (BiosColorScene::PhoneBook, &PHONE_BOOK_ANCHORS),
    (BiosColorScene::Calendar, &CALENDAR_ANCHORS),
    (BiosColorScene::Calculator, &CALCULATOR_ANCHORS),
    (BiosColorScene::HighScore, &HIGH_SCORE_ANCHORS),
    (BiosColorScene::Solitaire, &SOLITAIRE_ANCHORS),
];

/// Default BIOS theme (loading animation, flashes, dialogs and any screen
/// without a tailored palette): the menu's cartridge blue, with a pen 4 close
/// to the white flashes so fades stay continuous.
const BIOS_UI_PALETTE: Palette = [
    [0x16, 0x28, 0x3A],
    [0x2C, 0x4A, 0x65],
    [0x4D, 0x8A, 0xC0],
    [0xAA, 0xC6, 0xDB],
    [0xEE, 0xF0, 0xEA],
];

const PHONE_BOOK_PALETTE: Palette = MENU_PALETTES[1];
const CALENDAR_PALETTE: Palette = MENU_PALETTES[2];
const CALCULATOR_PALETTE: Palette = MENU_PALETTES[3];
const HIGH_SCORE_PALETTE: Palette = MENU_PALETTES[4];
const SOLITAIRE_PALETTE: Palette = MENU_PALETTES[5];
const APP_BACKGROUND: [u8; 3] = MENU_PALETTES[0][4];

const GOLD_PALETTE: Palette = [
    [0x4A, 0x30, 0x08],
    [0xD8, 0xA0, 0x20],
    [0xF0, 0xC8, 0x40],
    [0xF8, 0xE4, 0x90],
    APP_BACKGROUND,
];

const SUNDAY_PALETTE: Palette = [
    [0x7A, 0x14, 0x18],
    [0xB0, 0x30, 0x30],
    [0xD8, 0x60, 0x60],
    [0xF0, 0xB0, 0xA0],
    APP_BACKGROUND,
];

const CALCULATOR_LCD_PALETTE: Palette = [
    [0x1E, 0x2A, 0x22],
    [0x3C, 0x4E, 0x40],
    [0x6E, 0x84, 0x70],
    [0xA8, 0xBC, 0xA0],
    [0xC4, 0xD4, 0xB4],
];

const FELT: [u8; 3] = [0x2E, 0x7D, 0x4A];
const FELT_SLOT: [u8; 3] = [0x22, 0x5E, 0x38];
const CARD_PALETTE: Palette = [
    [0x18, 0x18, 0x1C],
    [0x3C, 0x3C, 0x44],
    [0xC8, 0x24, 0x34],
    [0xE8, 0xA8, 0xA8],
    [0xF6, 0xF4, 0xEC],
];

/// Inclusive screen rectangle.
#[derive(Clone, Copy)]
struct Rect {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Rect {
    fn contains(self, x: usize, y: usize) -> bool {
        (self.left..=self.right).contains(&x) && (self.top..=self.bottom).contains(&y)
    }
}

/// The shared "Do you want to Exit?" box drawn over every application.
const EXIT_DIALOG: Rect = Rect {
    left: 8,
    top: 40,
    right: 184,
    bottom: 120,
};
const EXIT_DIALOG_FRAME_WIDTH: usize = 4;
const EXIT_DIALOG_FRAME_MIN_PERCENT: usize = 95;

const PHONE_BOOK_SMILEYS: Rect = Rect {
    left: 15,
    top: 0,
    right: 34,
    bottom: 79,
};
const CALENDAR_SUNDAY: Rect = Rect {
    left: 15,
    top: 14,
    right: 36,
    bottom: 112,
};
const CALCULATOR_LCD: Rect = Rect {
    left: 29,
    top: 13,
    right: 163,
    bottom: 34,
};
const HIGH_SCORE_STARS: Rect = Rect {
    left: 0,
    top: 16,
    right: 16,
    bottom: SCREEN_HEIGHT - 1,
};
/// First row of the solitaire table below the timer and score bar.
const SOLITAIRE_TABLE_TOP: usize = 24;

/// The built-in application whose fixed chrome is on screen, if any.
pub(crate) fn app_scene(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> Option<BiosColorScene> {
    APP_ROUTES.iter().find_map(|&(scene, anchors)| {
        let matches = anchors
            .iter()
            .filter(|&&(x, y, crc)| anchor_crc(framebuffer, x, y) == crc)
            .count();
        (matches >= APP_ANCHOR_MIN_MATCHES).then_some(scene)
    })
}

/// Whether a BIOS-owned frame belongs to the dark startup intro.
pub(crate) fn intro_frame(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> bool {
    let dark = framebuffer.iter().filter(|&&pen| pen == 0).count();
    dark * 100 >= FRAMEBUFFER_SIZE * INTRO_DARK_MIN_PERCENT
}

/// Colours a frame already classified as a BIOS scene.
pub(crate) fn bios_scene_rgba(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    scene: BiosColorScene,
) -> Vec<u8> {
    let dialog = matches!(
        scene,
        BiosColorScene::PhoneBook
            | BiosColorScene::Calendar
            | BiosColorScene::Calculator
            | BiosColorScene::HighScore
            | BiosColorScene::Solitaire
    ) && exit_dialog_visible(framebuffer);
    let solitaire = (scene == BiosColorScene::Solitaire).then(|| solitaire_table(framebuffer));

    let mut output = Vec::with_capacity(FRAMEBUFFER_SIZE * 4);
    for (index, &pen) in framebuffer.iter().enumerate() {
        let x = index % SCREEN_WIDTH;
        let y = index / SCREEN_WIDTH;
        let pen = pen as usize;
        let rgb = if dialog && EXIT_DIALOG.contains(x, y) {
            BIOS_UI_PALETTE[pen]
        } else {
            match scene {
                BiosColorScene::StartupLogo | BiosColorScene::Intro => LOGO_PALETTE[pen],
                BiosColorScene::MainMenu => MENU_PALETTES[menu_icon_region(x, y)][pen],
                BiosColorScene::PhoneBook if PHONE_BOOK_SMILEYS.contains(x, y) => GOLD_PALETTE[pen],
                BiosColorScene::PhoneBook => PHONE_BOOK_PALETTE[pen],
                BiosColorScene::Calendar if CALENDAR_SUNDAY.contains(x, y) => SUNDAY_PALETTE[pen],
                BiosColorScene::Calendar => CALENDAR_PALETTE[pen],
                BiosColorScene::Calculator if CALCULATOR_LCD.contains(x, y) => {
                    CALCULATOR_LCD_PALETTE[pen]
                }
                BiosColorScene::Calculator => CALCULATOR_PALETTE[pen],
                BiosColorScene::HighScore if HIGH_SCORE_STARS.contains(x, y) => GOLD_PALETTE[pen],
                BiosColorScene::HighScore => HIGH_SCORE_PALETTE[pen],
                BiosColorScene::Solitaire => match solitaire.as_ref().map(|t| t[index]) {
                    Some(TableCell::Felt) => FELT,
                    Some(TableCell::Slot) => FELT_SLOT,
                    Some(TableCell::Card) => CARD_PALETTE[pen],
                    _ => SOLITAIRE_PALETTE[pen],
                },
                BiosColorScene::BiosUi => BIOS_UI_PALETTE[pen],
            }
        };
        output.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 0xFF]);
    }
    output
}

/// Copies the coloured columns of the last BIOS frame that the cartridge has
/// not yet redrawn, so the launch wipe does not flash back to green.
/// Columns of a single pen carry no picture and are left alone.
pub(crate) fn carry_launch_columns(
    rgba: &mut [u8],
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    last_bios: &[u8; FRAMEBUFFER_SIZE],
    last_bios_rgba: &[u8],
) {
    for x in 0..SCREEN_WIDTH {
        let column = (0..SCREEN_HEIGHT).map(|y| y * SCREEN_WIDTH + x);
        let first = last_bios[x];
        let mut uniform = true;
        let mut same = true;
        for index in column.clone() {
            uniform &= last_bios[index] == first;
            same &= framebuffer[index] == last_bios[index];
        }
        if same && !uniform {
            for index in column {
                rgba[index * 4..index * 4 + 4]
                    .copy_from_slice(&last_bios_rgba[index * 4..index * 4 + 4]);
            }
        }
    }
}

fn exit_dialog_visible(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> bool {
    let rect = EXIT_DIALOG;
    let width = EXIT_DIALOG_FRAME_WIDTH;
    let mut frame_pixels = 0;
    let mut dark_pixels = 0;
    for y in rect.top..=rect.bottom {
        for x in rect.left..=rect.right {
            let on_frame = x < rect.left + width
                || x > rect.right - width
                || y < rect.top + width
                || y > rect.bottom - width;
            if on_frame {
                frame_pixels += 1;
                dark_pixels += usize::from(framebuffer[y * SCREEN_WIDTH + x] == 0);
            }
        }
    }
    dark_pixels * 100 >= frame_pixels * EXIT_DIALOG_FRAME_MIN_PERCENT
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TableCell {
    Bar,
    Felt,
    Slot,
    Card,
}

/// Splits the solitaire table into felt (pen 4 reachable from the table
/// edges), empty foundation slots (pen 2 touching the felt) and cards.
fn solitaire_table(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> Vec<TableCell> {
    let mut cells = vec![TableCell::Card; FRAMEBUFFER_SIZE];
    cells[..SOLITAIRE_TABLE_TOP * SCREEN_WIDTH].fill(TableCell::Bar);

    let edges = (0..SCREEN_WIDTH)
        .flat_map(|x| [(x, SOLITAIRE_TABLE_TOP), (x, SCREEN_HEIGHT - 1)])
        .chain((SOLITAIRE_TABLE_TOP..SCREEN_HEIGHT).flat_map(|y| [(0, y), (SCREEN_WIDTH - 1, y)]))
        .map(|(x, y)| y * SCREEN_WIDTH + x);
    let felt_seeds: Vec<usize> = edges.filter(|&i| framebuffer[i] == 4).collect();
    flood(framebuffer, &mut cells, felt_seeds, 4, TableCell::Felt);

    let slot_seeds: Vec<usize> = (SOLITAIRE_TABLE_TOP * SCREEN_WIDTH..FRAMEBUFFER_SIZE)
        .filter(|&i| {
            framebuffer[i] == 2
                && neighbours(i)
                    .any(|n| n >= SOLITAIRE_TABLE_TOP * SCREEN_WIDTH && cells[n] == TableCell::Felt)
        })
        .collect();
    flood(framebuffer, &mut cells, slot_seeds, 2, TableCell::Slot);
    cells
}

fn flood(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    cells: &mut [TableCell],
    mut stack: Vec<usize>,
    pen: u8,
    cell: TableCell,
) {
    while let Some(index) = stack.pop() {
        if cells[index] != TableCell::Card || framebuffer[index] != pen {
            continue;
        }
        cells[index] = cell;
        stack.extend(neighbours(index));
    }
}

fn neighbours(index: usize) -> impl Iterator<Item = usize> {
    let x = index % SCREEN_WIDTH;
    let y = index / SCREEN_WIDTH;
    [
        (x > 0).then(|| index - 1),
        (x + 1 < SCREEN_WIDTH).then(|| index + 1),
        (y > 0).then(|| index - SCREEN_WIDTH),
        (y + 1 < SCREEN_HEIGHT).then(|| index + SCREEN_WIDTH),
    ]
    .into_iter()
    .flatten()
}

fn anchor_crc(framebuffer: &[u8; FRAMEBUFFER_SIZE], x: usize, y: usize) -> u32 {
    let mut block = [0; ANCHOR_BLOCK_SIZE * ANCHOR_BLOCK_SIZE];
    for row in 0..ANCHOR_BLOCK_SIZE {
        let source = (y + row) * SCREEN_WIDTH + x;
        let target = row * ANCHOR_BLOCK_SIZE;
        block[target..target + ANCHOR_BLOCK_SIZE]
            .copy_from_slice(&framebuffer[source..source + ANCHOR_BLOCK_SIZE]);
    }
    crc32(&block)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(pen: u8) -> Box<[u8; FRAMEBUFFER_SIZE]> {
        Box::new([pen; FRAMEBUFFER_SIZE])
    }

    #[test]
    fn plain_frames_match_no_application() {
        for pen in 0..5 {
            assert_eq!(app_scene(&frame(pen)), None);
        }
    }

    #[test]
    fn intro_needs_a_mostly_dark_frame() {
        assert!(intro_frame(&frame(0)));
        assert!(!intro_frame(&frame(4)));
        let mut mixed = frame(0);
        mixed[..FRAMEBUFFER_SIZE * 31 / 100].fill(4);
        assert!(!intro_frame(&mixed));
        let mut mostly_dark = frame(0);
        mostly_dark[..FRAMEBUFFER_SIZE * 29 / 100].fill(4);
        assert!(intro_frame(&mostly_dark));
    }

    #[test]
    fn exit_dialog_uses_the_default_theme_inside_its_box() {
        let mut framebuffer = frame(4);
        for y in EXIT_DIALOG.top..=EXIT_DIALOG.bottom {
            for x in EXIT_DIALOG.left..=EXIT_DIALOG.right {
                let inner = (EXIT_DIALOG.left + EXIT_DIALOG_FRAME_WIDTH
                    ..=EXIT_DIALOG.right - EXIT_DIALOG_FRAME_WIDTH)
                    .contains(&x)
                    && (EXIT_DIALOG.top + EXIT_DIALOG_FRAME_WIDTH
                        ..=EXIT_DIALOG.bottom - EXIT_DIALOG_FRAME_WIDTH)
                        .contains(&y);
                if !inner {
                    framebuffer[y * SCREEN_WIDTH + x] = 0;
                }
            }
        }
        assert!(exit_dialog_visible(&framebuffer));
        let rgba = bios_scene_rgba(&framebuffer, BiosColorScene::Calendar);
        let pixel = |x: usize, y: usize| {
            let i = (y * SCREEN_WIDTH + x) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        assert_eq!(pixel(100, 80), BIOS_UI_PALETTE[4]);
        assert_eq!(pixel(100, 140), CALENDAR_PALETTE[4]);
        // The Sunday column keeps its accent outside the box.
        assert_eq!(pixel(20, 20), SUNDAY_PALETTE[4]);
        assert!(!exit_dialog_visible(&frame(4)));
    }

    #[test]
    fn solitaire_splits_felt_slots_and_cards() {
        let mut framebuffer = frame(4);
        // A card: pen 0 border around a pen 4 face holding a pen 2 suit.
        for y in 40..=80 {
            for x in 20..=50 {
                let border = x == 20 || x == 50 || y == 40 || y == 80;
                framebuffer[y * SCREEN_WIDTH + x] = if border { 0 } else { 4 };
            }
        }
        framebuffer[60 * SCREEN_WIDTH + 35] = 2;
        // An empty foundation slot: pen 2 directly on the felt.
        for y in 40..=80 {
            for x in 100..=130 {
                framebuffer[y * SCREEN_WIDTH + x] = 2;
            }
        }
        let rgba = bios_scene_rgba(&framebuffer, BiosColorScene::Solitaire);
        let pixel = |x: usize, y: usize| {
            let i = (y * SCREEN_WIDTH + x) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        assert_eq!(pixel(5, 100), FELT);
        assert_eq!(pixel(110, 60), FELT_SLOT);
        assert_eq!(pixel(30, 50), CARD_PALETTE[4]);
        assert_eq!(pixel(35, 60), CARD_PALETTE[2]);
        assert_eq!(pixel(5, 5), SOLITAIRE_PALETTE[4]);
    }

    #[test]
    fn carry_copies_only_unchanged_pictured_columns() {
        let mut last = frame(4);
        for y in 0..SCREEN_HEIGHT {
            last[y * SCREEN_WIDTH + 10] = (y % 5) as u8;
            last[y * SCREEN_WIDTH + 11] = (y % 5) as u8;
        }
        let mut current = last.clone();
        current[5 * SCREEN_WIDTH + 11] = 4;
        let last_rgba = vec![0xAA; FRAMEBUFFER_SIZE * 4];
        let mut rgba = vec![0x11; FRAMEBUFFER_SIZE * 4];
        carry_launch_columns(&mut rgba, &current, &last, &last_rgba);
        let at = |x: usize, y: usize| rgba[(y * SCREEN_WIDTH + x) * 4];
        assert_eq!(
            at(10, 0),
            0xAA,
            "unchanged column with a picture is carried"
        );
        assert_eq!(at(11, 0), 0x11, "redrawn column is not carried");
        assert_eq!(at(12, 0), 0x11, "uniform column is not carried");
    }
}
