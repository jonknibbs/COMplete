//! BIOS colour: display-only colours for every BIOS-owned screen (the startup
//! intro, the main menu, the built-in applications and their dialogs, and
//! the cartridge loading animation), switched on by the host's BIOS colour
//! option. See `docs/bios-colour-plan.md`.

mod solitaire;

use gc_core::bios::BiosInfo;
use gc_core::enhance::{Enhancement, PresentCtx};
use gc_core::presentation::{FrameOwner, bios_colour_supported, bios_menu_visible, lcd_rgba};
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

use crate::detect::{
    FRAMEBUFFER_SIZE, Palette, Rect, SignatureBlock, block_crc, signature_matches,
};
use solitaire::{TableCell, solitaire_table};

/// Registry id: always built; active while the host option is on.
pub const ID: &str = "bios/colour";

/// The BIOS colour enhancement.
pub struct BiosColour;

impl Enhancement for BiosColour {
    fn id(&self) -> &'static str {
        ID
    }

    fn present(&self, ctx: &PresentCtx, rgba: &mut [u8]) -> bool {
        if !ctx.bios_colour {
            return false;
        }
        let Some(scene) = bios_colour_scene_for_owner(ctx.framebuffer, ctx.bios, ctx.owner) else {
            return false;
        };
        rgba.copy_from_slice(&bios_scene_rgba(ctx.framebuffer, scene));
        true
    }

    fn finish(&self, ctx: &PresentCtx, rgba: &mut [u8]) {
        if ctx.bios_colour
            && ctx.owner == FrameOwner::Cartridge
            && ctx.frames_since_launch <= LAUNCH_CARRY_FRAMES
        {
            carry_launch(rgba, ctx.framebuffer, ctx.last_bios_frame, ctx.bios);
        }
    }
}

const LOGO_SIGNATURE_BLOCK_SIZE: usize = 16;
// Captured from repeated logo frames; the threshold allows a few blocks to
// differ without weakening the match.
const LOGO_SIGNATURE_MIN_MATCHES: usize = 30;

const LOGO_SIGNATURE: [SignatureBlock; 39] = [
    (16, 48, 0x1DCF_475F),
    (32, 48, 0xEE12_47A5),
    (48, 48, 0x2FEE_C9B4),
    (64, 48, 0xCF49_AA59),
    (80, 48, 0x4B3B_B808),
    (96, 48, 0x62EF_C2D9),
    (112, 48, 0xBBFA_2702),
    (128, 48, 0x3766_B90D),
    (16, 64, 0x9AB3_291E),
    (32, 64, 0x8CE2_2444),
    (48, 64, 0x79B7_A1E0),
    (64, 64, 0xFE85_757A),
    (80, 64, 0x1A2C_072F),
    (96, 64, 0xA729_71B1),
    (112, 64, 0x3B6A_2AA4),
    (128, 64, 0xFDBC_2506),
    (144, 64, 0x7AC2_E72A),
    (160, 64, 0xE49C_480A),
    (176, 64, 0xAB2B_E430),
    (0, 80, 0x95B3_8A40),
    (16, 80, 0xD104_4382),
    (32, 80, 0x3CC2_4D3F),
    (48, 80, 0xBADF_92D9),
    (64, 80, 0x13D6_C825),
    (80, 80, 0xC834_062C),
    (96, 80, 0x13D6_C825),
    (112, 80, 0xAC48_F5B0),
    (128, 80, 0x13D6_C825),
    (144, 80, 0x13D6_C825),
    (160, 80, 0xAD41_8E3E),
    (176, 80, 0x84D7_6CF1),
    (192, 80, 0x058E_46BB),
    (0, 96, 0xBD4F_A64F),
    (16, 96, 0x25E9_9413),
    (32, 96, 0x07BD_59C2),
    (144, 96, 0x5F55_D312),
    (160, 96, 0x509B_1990),
    (176, 96, 0x2756_D5A6),
    (192, 96, 0xCC94_780F),
];

const ANCHOR_BLOCK_SIZE: usize = 8;
type AnchorBlock = SignatureBlock;

const LOGO_PALETTE: [[u8; 3]; 5] = [
    [0x10, 0x1A, 0x3A],
    [0x9B, 0x71, 0x30],
    [0x5E, 0xAE, 0xD2],
    [0xC6, 0xD8, 0xD8],
    [0xF2, 0xF2, 0xED],
];

const MENU_PALETTES: [[[u8; 3]; 5]; 6] = [
    [
        [0x16, 0x28, 0x3A],
        [0x2C, 0x4A, 0x65],
        [0x4D, 0x8A, 0xC0],
        [0xAA, 0xC6, 0xDB],
        [0xD6, 0xD9, 0xD4],
    ],
    [
        [0x12, 0x31, 0x36],
        [0x29, 0x66, 0x69],
        [0x63, 0xA8, 0xA0],
        [0xB4, 0xD8, 0xCB],
        [0xD6, 0xD9, 0xD4],
    ],
    [
        [0x44, 0x28, 0x14],
        [0x8C, 0x5B, 0x2E],
        [0xD8, 0x97, 0x54],
        [0xF1, 0xCF, 0x99],
        [0xD6, 0xD9, 0xD4],
    ],
    [
        [0x1C, 0x30, 0x3E],
        [0x42, 0x67, 0x78],
        [0x7A, 0xA3, 0xB0],
        [0xC4, 0xD8, 0xD8],
        [0xD6, 0xD9, 0xD4],
    ],
    [
        [0x31, 0x28, 0x44],
        [0x65, 0x4F, 0x84],
        [0xA4, 0x8A, 0xC4],
        [0xDC, 0xD0, 0xEB],
        [0xD6, 0xD9, 0xD4],
    ],
    [
        [0x25, 0x3B, 0x2A],
        [0x4E, 0x76, 0x51],
        [0x77, 0xA7, 0x7E],
        [0xBE, 0xD3, 0xAC],
        [0xD6, 0xD9, 0xD4],
    ],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BiosColourScene {
    /// The finished Game.com logo, matched by its exact signature.
    StartupLogo,
    /// Any other mostly-dark intro frame (sphere, starburst, flying TIGER).
    Intro,
    MainMenu,
    PhoneBook,
    Calendar,
    Calculator,
    HighScore,
    Solitaire,
    /// Any other BIOS-owned screen: the cartridge loading animation, white
    /// flashes and fades, and screens without a tailored palette.
    BiosUi,
}

/// The BIOS scene for a frame of unknown ownership; only the exact menu and
/// logo signatures are recognised.
pub fn bios_colour_scene(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
) -> Option<BiosColourScene> {
    bios_colour_scene_for_owner(framebuffer, bios, FrameOwner::Unknown)
}

/// The BIOS scene for a frame produced by `owner`. Every BIOS-owned frame on
/// a supported BIOS has a scene; cartridge-owned frames never do.
pub fn bios_colour_scene_for_owner(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
    owner: FrameOwner,
) -> Option<BiosColourScene> {
    if !bios_colour_supported(bios) || owner == FrameOwner::Cartridge {
        return None;
    }

    if bios_menu_visible(framebuffer) {
        Some(BiosColourScene::MainMenu)
    } else if signature_matches(
        framebuffer,
        &LOGO_SIGNATURE,
        LOGO_SIGNATURE_BLOCK_SIZE,
        LOGO_SIGNATURE_MIN_MATCHES,
    ) {
        Some(BiosColourScene::StartupLogo)
    } else if owner != FrameOwner::Bios {
        None
    } else if let Some(app) = app_scene(framebuffer) {
        Some(app)
    } else if intro_frame(framebuffer) {
        Some(BiosColourScene::Intro)
    } else {
        Some(BiosColourScene::BiosUi)
    }
}

/// The frame in the LCD palette, or in BIOS colour when `enabled` and the
/// frame is a recognised BIOS scene.
pub fn framebuffer_rgba_with_bios_colour(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
    enabled: bool,
) -> Vec<u8> {
    framebuffer_rgba_with_owner(framebuffer, bios, FrameOwner::Unknown, enabled)
}

/// As [`framebuffer_rgba_with_bios_colour`] for a frame whose producer is known.
pub fn framebuffer_rgba_with_owner(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
    owner: FrameOwner,
    bios_colour_enabled: bool,
) -> Vec<u8> {
    match bios_colour_enabled
        .then(|| bios_colour_scene_for_owner(framebuffer, bios, owner))
        .flatten()
    {
        Some(scene) => bios_scene_rgba(framebuffer, scene),
        None => lcd_rgba(framebuffer),
    }
}

/// Colours the last BIOS-owned frame and copies its columns that a freshly
/// launched cartridge has not redrawn yet into `rgba`.
fn carry_launch(
    rgba: &mut [u8],
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    last_bios: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
) {
    if let Some(scene) = bios_colour_scene_for_owner(last_bios, bios, FrameOwner::Bios) {
        let last_rgba = bios_scene_rgba(last_bios, scene);
        carry_launch_columns(rgba, framebuffer, last_bios, &last_rgba);
    }
}

fn menu_icon_region(x: usize, y: usize) -> usize {
    let column = match x {
        0..=65 => 0,
        66..=132 => 1,
        _ => 2,
    };
    column + if y >= 80 { 3 } else { 0 }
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

const APP_ROUTES: [(BiosColourScene, &[AnchorBlock]); 5] = [
    (BiosColourScene::PhoneBook, &PHONE_BOOK_ANCHORS),
    (BiosColourScene::Calendar, &CALENDAR_ANCHORS),
    (BiosColourScene::Calculator, &CALCULATOR_ANCHORS),
    (BiosColourScene::HighScore, &HIGH_SCORE_ANCHORS),
    (BiosColourScene::Solitaire, &SOLITAIRE_ANCHORS),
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
/// The built-in application whose fixed chrome is on screen, if any.
fn app_scene(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> Option<BiosColourScene> {
    APP_ROUTES.iter().find_map(|&(scene, anchors)| {
        let matches = anchors
            .iter()
            .filter(|&&(x, y, crc)| block_crc(framebuffer, x, y, ANCHOR_BLOCK_SIZE) == crc)
            .count();
        (matches >= APP_ANCHOR_MIN_MATCHES).then_some(scene)
    })
}

/// Whether a BIOS-owned frame belongs to the dark startup intro.
fn intro_frame(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> bool {
    let dark = framebuffer.iter().filter(|&&pen| pen == 0).count();
    dark * 100 >= FRAMEBUFFER_SIZE * INTRO_DARK_MIN_PERCENT
}

/// Colours a frame already classified as a BIOS scene.
fn bios_scene_rgba(framebuffer: &[u8; FRAMEBUFFER_SIZE], scene: BiosColourScene) -> Vec<u8> {
    let dialog = matches!(
        scene,
        BiosColourScene::PhoneBook
            | BiosColourScene::Calendar
            | BiosColourScene::Calculator
            | BiosColourScene::HighScore
            | BiosColourScene::Solitaire
    ) && exit_dialog_visible(framebuffer);
    let solitaire = (scene == BiosColourScene::Solitaire).then(|| solitaire_table(framebuffer));

    let mut output = Vec::with_capacity(FRAMEBUFFER_SIZE * 4);
    for (index, &pen) in framebuffer.iter().enumerate() {
        let x = index % SCREEN_WIDTH;
        let y = index / SCREEN_WIDTH;
        let pen = pen as usize;
        let rgb = if dialog && EXIT_DIALOG.contains(x, y) {
            BIOS_UI_PALETTE[pen]
        } else {
            match scene {
                BiosColourScene::StartupLogo | BiosColourScene::Intro => LOGO_PALETTE[pen],
                BiosColourScene::MainMenu => MENU_PALETTES[menu_icon_region(x, y)][pen],
                BiosColourScene::PhoneBook if PHONE_BOOK_SMILEYS.contains(x, y) => GOLD_PALETTE[pen],
                BiosColourScene::PhoneBook => PHONE_BOOK_PALETTE[pen],
                BiosColourScene::Calendar if CALENDAR_SUNDAY.contains(x, y) => SUNDAY_PALETTE[pen],
                BiosColourScene::Calendar => CALENDAR_PALETTE[pen],
                BiosColourScene::Calculator if CALCULATOR_LCD.contains(x, y) => {
                    CALCULATOR_LCD_PALETTE[pen]
                }
                BiosColourScene::Calculator => CALCULATOR_PALETTE[pen],
                BiosColourScene::HighScore if HIGH_SCORE_STARS.contains(x, y) => GOLD_PALETTE[pen],
                BiosColourScene::HighScore => HIGH_SCORE_PALETTE[pen],
                BiosColourScene::Solitaire => match solitaire.as_ref().map(|t| t[index]) {
                    Some(TableCell::Felt) => FELT,
                    Some(TableCell::Slot) => FELT_SLOT,
                    Some(TableCell::Card) => CARD_PALETTE[pen],
                    _ => SOLITAIRE_PALETTE[pen],
                },
                BiosColourScene::BiosUi => BIOS_UI_PALETTE[pen],
            }
        };
        output.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 0xFF]);
    }
    output
}

/// Copies the coloured columns of the last BIOS frame that the cartridge has
/// not yet redrawn, so the launch wipe does not flash back to green.
/// Columns of a single pen carry no picture and are left alone.
fn carry_launch_columns(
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

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::bios::{INTERNAL_CRC, KERNEL_CRC};
    use gc_core::system::PENS;

    fn known_bios_info() -> BiosInfo {
        BiosInfo {
            internal_crc: INTERNAL_CRC,
            kernel_crc: KERNEL_CRC,
        }
    }

    #[test]
    fn disabled_and_unmatched_frames_use_the_original_lcd_palette() {
        let framebuffer = Box::new([4; FRAMEBUFFER_SIZE]);
        let expected: Vec<u8> = framebuffer
            .iter()
            .flat_map(|&pen| {
                let [r, g, b] = PENS[pen as usize];
                [r, g, b, 0xFF]
            })
            .collect();

        assert_eq!(
            framebuffer_rgba_with_bios_colour(&framebuffer, known_bios_info(), false),
            expected
        );
        assert_eq!(
            framebuffer_rgba_with_bios_colour(&framebuffer, known_bios_info(), true),
            expected
        );
        assert_eq!(bios_colour_scene(&framebuffer, known_bios_info()), None);
    }

    #[test]
    fn unknown_bios_never_matches_a_colour_scene() {
        let framebuffer = Box::new([0; FRAMEBUFFER_SIZE]);
        let unknown = BiosInfo {
            internal_crc: INTERNAL_CRC ^ 1,
            kernel_crc: KERNEL_CRC,
        };

        assert!(!bios_colour_supported(unknown));
        assert_eq!(bios_colour_scene(&framebuffer, unknown), None);
        assert_eq!(
            framebuffer_rgba_with_bios_colour(&framebuffer, unknown, true),
            framebuffer_rgba_with_bios_colour(&framebuffer, unknown, false)
        );
    }

    #[test]
    fn menu_region_layout_uses_six_distinct_icon_palettes() {
        assert_eq!(menu_icon_region(10, 40), 0);
        assert_eq!(menu_icon_region(90, 40), 1);
        assert_eq!(menu_icon_region(180, 40), 2);
        assert_eq!(menu_icon_region(10, 120), 3);
        assert_eq!(menu_icon_region(90, 120), 4);
        assert_eq!(menu_icon_region(180, 120), 5);
    }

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
        let rgba = bios_scene_rgba(&framebuffer, BiosColourScene::Calendar);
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
        let rgba = bios_scene_rgba(&framebuffer, BiosColourScene::Solitaire);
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
