//! Optional display-only colour treatment for positively identified scenes.

use crate::bios::{BiosInfo, INTERNAL_CRC, KERNEL_CRC};
use crate::crc32::crc32;
use crate::system::{PENS, SCREEN_HEIGHT, SCREEN_WIDTH};

const FRAMEBUFFER_SIZE: usize = SCREEN_WIDTH * SCREEN_HEIGHT;
const SIGNATURE_BLOCK_SIZE: usize = 16;
const SMALL_SIGNATURE_BLOCK_SIZE: usize = 8;
type SignatureBlock = (usize, usize, u32);

// Signatures come from repeated captures of each scene; thresholds allow a
// few animated or selected icon blocks to differ without weakening the match.
const LOGO_SIGNATURE_MIN_MATCHES: usize = 30;
const MENU_SIGNATURE_MIN_MATCHES: usize = 15;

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

const MENU_SIGNATURE: [SignatureBlock; 20] = [
    (0, 0, 0x9957_FEC8),
    (16, 0, 0x870B_B220),
    (32, 0, 0xAEEF_6ADC),
    (160, 0, 0xAC33_BC26),
    (176, 0, 0x3A05_1117),
    (48, 16, 0xA1AF_82CE),
    (64, 16, 0x18CD_AB92),
    (112, 32, 0xE091_9A0B),
    (112, 48, 0x3C17_827E),
    (48, 64, 0xEC76_0FC5),
    (112, 64, 0xF013_B652),
    (80, 80, 0x8EAB_E01E),
    (112, 80, 0xC420_FE54),
    (128, 96, 0xD9BA_2634),
    (0, 112, 0xE455_91F0),
    (64, 112, 0x8237_E078),
    (128, 112, 0xC9DD_710C),
    (0, 128, 0xAD82_E0F9),
    (64, 128, 0x4607_8C48),
    (0, 144, 0x39A9_41E4),
];

/// Whole-frame CRC of the static Lights Out copyright screen.
const LIGHTS_OUT_COPYRIGHT_CRC: u32 = 0xCE98_AC79;

/// The "PUZZLE" panel label shared by the setup and gameplay screens. It stays
/// visible under both dialogs and during half-drawn board redraws.
const LIGHTS_OUT_BOARD_ANCHOR: [SignatureBlock; 5] = [
    (160, 28, 0x3264_A4DF),
    (168, 28, 0xA9FB_3ABD),
    (176, 28, 0xD27B_1E5C),
    (184, 28, 0x0323_7010),
    (192, 28, 0x71A0_CB5A),
];

/// Title bar and the 1-5 digit row of the "ENTER PUZZLE NO." keypad.
const LIGHTS_OUT_KEYPAD_SIGNATURE_MIN_MATCHES: usize = 17;
const LIGHTS_OUT_KEYPAD_SIGNATURE: [SignatureBlock; 20] = [
    (64, 18, 0x32E1_A60C),
    (72, 18, 0x004D_A226),
    (80, 18, 0x0FC2_3D9F),
    (88, 18, 0xEC4C_A39E),
    (96, 18, 0x3935_C9D0),
    (104, 18, 0xF9BA_FA2A),
    (112, 18, 0x0374_2ED5),
    (120, 18, 0x8703_0E54),
    (128, 18, 0xB26E_8C71),
    (136, 18, 0xE259_CF42),
    (64, 64, 0xB665_46CB),
    (72, 64, 0xFA3C_4BA7),
    (80, 64, 0x78C8_DB25),
    (88, 64, 0x0F86_2099),
    (96, 64, 0xEE28_D639),
    (104, 64, 0x8A43_1EA0),
    (112, 64, 0x1C78_3574),
    (120, 64, 0xD76B_A676),
    (128, 64, 0xC676_A11A),
    (136, 64, 0x4DA1_76D0),
];

struct LightsOutSignatures<'a> {
    copyright_crc: u32,
    board_anchor: &'a [SignatureBlock],
    keypad: &'a [SignatureBlock],
}

const LIGHTS_OUT_SIGNATURES: LightsOutSignatures<'static> = LightsOutSignatures {
    copyright_crc: LIGHTS_OUT_COPYRIGHT_CRC,
    board_anchor: &LIGHTS_OUT_BOARD_ANCHOR,
    keypad: &LIGHTS_OUT_KEYPAD_SIGNATURE,
};

pub(crate) const LOGO_PALETTE: [[u8; 3]; 5] = [
    [0x10, 0x1A, 0x3A],
    [0x9B, 0x71, 0x30],
    [0x5E, 0xAE, 0xD2],
    [0xC6, 0xD8, 0xD8],
    [0xF2, 0xF2, 0xED],
];

pub(crate) const MENU_PALETTES: [[[u8; 3]; 5]; 6] = [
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

const LIGHTS_OUT_LIT_PALETTE: [[u8; 3]; 5] = [
    [0x19, 0x0C, 0x11],
    [0x6A, 0x16, 0x20],
    [0xD8, 0x00, 0x26],
    [0xFF, 0x17, 0x44],
    [0xFF, 0x8A, 0x96],
];

const LIGHTS_OUT_UNLIT_PALETTE: [[u8; 3]; 5] = [
    [0x22, 0x22, 0x2C],
    [0x34, 0x34, 0x42],
    [0x70, 0x70, 0x7E],
    [0x99, 0x99, 0xA5],
    [0xD0, 0xD0, 0xD4],
];

const LIGHTS_OUT_BODY_PALETTE: [[u8; 3]; 5] = [
    [0x13, 0x14, 0x18],
    [0x3F, 0x41, 0x44],
    [0x75, 0x77, 0x7A],
    [0xB5, 0xB7, 0xB5],
    [0xA4, 0xA6, 0xA6],
];

/// Panel art outside the button faces: outlines, bevels and a dark recessed
/// background so the buttons stand out from the grey board surround.
const LIGHTS_OUT_CONTROL_PALETTE: [[u8; 3]; 5] = [
    [0x0C, 0x0D, 0x10],
    [0x55, 0x32, 0x0A],
    [0xFF, 0xE0, 0x8A],
    [0xF9, 0xD9, 0x81],
    [0x2C, 0x30, 0x3A],
];

/// Pen 4 enclosed by a button outline: the button face, or the lettering of
/// a pressed (inverted) button.
const LIGHTS_OUT_CONTROL_FACE: [u8; 3] = [0xF5, 0xB4, 0x2A];

/// The "PUZZLE n" label drawn straight onto the recessed panel background.
const LIGHTS_OUT_PANEL_LABEL_PALETTE: [[u8; 3]; 5] = [
    [0xF9, 0xD9, 0x81],
    [0x55, 0x32, 0x0A],
    [0xC5, 0x8F, 0x28],
    [0xF9, 0xD9, 0x81],
    [0x2C, 0x30, 0x3A],
];

const LIGHTS_OUT_TITLE_PALETTE: [[u8; 3]; 5] = [
    [0x13, 0x14, 0x18],
    [0x2A, 0x2C, 0x34],
    [0x75, 0x77, 0x7A],
    [0xB5, 0xB7, 0xB5],
    [0xF2, 0xC2, 0x30],
];

const LIGHTS_OUT_DIALOG_PALETTE: [[u8; 3]; 5] = [
    [0x13, 0x14, 0x18],
    [0x3F, 0x41, 0x44],
    [0x75, 0x77, 0x7A],
    [0xB5, 0xB7, 0xB5],
    [0xEE, 0xEE, 0xEA],
];

const LIGHTS_OUT_KEYPAD_PALETTE: [[u8; 3]; 5] = [
    [0x13, 0x14, 0x18],
    [0x42, 0x32, 0x18],
    [0xC5, 0x8F, 0x28],
    [0xF9, 0xD9, 0x81],
    [0xEE, 0xEE, 0xEA],
];

const LIGHTS_OUT_COPYRIGHT_HEADING_PALETTE: [[u8; 3]; 5] = [
    [0xD8, 0x00, 0x26],
    [0x6A, 0x16, 0x20],
    [0xA0, 0x60, 0x68],
    [0xC8, 0xB0, 0xB0],
    [0xEE, 0xEE, 0xEA],
];

const LIGHTS_OUT_COPYRIGHT_TEXT_PALETTE: [[u8; 3]; 5] = [
    [0x24, 0x26, 0x2C],
    [0x4A, 0x4C, 0x52],
    [0x80, 0x82, 0x86],
    [0xB8, 0xBA, 0xBC],
    [0xEE, 0xEE, 0xEA],
];

const LIGHTS_OUT_COPYRIGHT_HEADING_BOTTOM: usize = 64;

const LIGHTS_OUT_BOARD_X: usize = 6;
const LIGHTS_OUT_BOARD_Y: usize = 7;
const LIGHTS_OUT_TITLE_X: usize = 1;
const LIGHTS_OUT_TITLE_Y: usize = 6;
const LIGHTS_OUT_TITLE_COLUMNS: usize = 8;
const LIGHTS_OUT_TITLE_ROWS: usize = 6;
const LIGHTS_OUT_TITLE_GAP_PEN: u8 = 1;
const LIGHTS_OUT_TITLE_MIN_CELLS: usize = 12;
const LIGHTS_OUT_TITLE_INTERIOR_MIN_PERCENT: usize = 90;
const LIGHTS_OUT_CELL_PITCH: usize = 25;
const LIGHTS_OUT_CELL_SIZE: usize = 23;
const LIGHTS_OUT_CELL_BORDER_WIDTH: usize = 3;
const LIGHTS_OUT_CELL_BORDER_PIXELS: usize = 240;
const LIGHTS_OUT_CELL_BORDER_MIN_PIXELS: usize = 90;
const LIGHTS_OUT_CELL_PARTIAL_BORDER_MIN_PIXELS: usize = 30;
const LIGHTS_OUT_CELL_SAMPLE_OFFSET: usize = 7;
const LIGHTS_OUT_CELL_SAMPLE_SIZE: usize = 8;
const LIGHTS_OUT_CELL_SAMPLE_MIN_VISIBLE: usize = 16;
// Fractions of the visible 8x8 sample: 48/64 lit or 32/64 unlit.
const LIGHTS_OUT_LIT_MIN_PIXELS: usize = 48;
const LIGHTS_OUT_UNLIT_MIN_PIXELS: usize = 32;
const LIGHTS_OUT_PANEL_X: core::ops::Range<usize> = 160..199;
/// Pen-4 columns between the panel separator and the panel buttons, which
/// belong to the panel background rather than the board surround.
const LIGHTS_OUT_PANEL_GAP_X: core::ops::Range<usize> = 158..160;
const LIGHTS_OUT_PANEL_LABEL_Y: core::ops::Range<usize> = 28..50;

const LIGHTS_OUT_EXIT_DIALOG: Rect = Rect {
    left: 8,
    top: 40,
    right: 184,
    bottom: 120,
};
const LIGHTS_OUT_EXIT_DIALOG_FRAME_WIDTH: usize = 4;
const LIGHTS_OUT_EXIT_DIALOG_FRAME_MIN_PERCENT: usize = 95;
const LIGHTS_OUT_KEYPAD: Rect = Rect {
    left: 61,
    top: 16,
    right: 149,
    bottom: 100,
};

/// Inclusive screen rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

    fn intersects(self, other: Rect) -> bool {
        self.left <= other.right
            && other.left <= self.right
            && self.top <= other.bottom
            && other.top <= self.bottom
    }
}

/// A dialog drawn over the Lights Out setup or gameplay board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightsOutOverlay {
    None,
    ExitDialog,
    Keypad,
}

impl LightsOutOverlay {
    fn rect(self) -> Option<Rect> {
        match self {
            Self::None => None,
            Self::ExitDialog => Some(LIGHTS_OUT_EXIT_DIALOG),
            Self::Keypad => Some(LIGHTS_OUT_KEYPAD),
        }
    }
}

/// A positively identified Lights Out screen. Cells are `Some(lit)` when the
/// visible button art is unambiguous and `None` when it is covered, cleared
/// or mid-redraw; unknown cells keep the neutral surround colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightsOutScene {
    Copyright,
    Title {
        cells: [Option<bool>; LIGHTS_OUT_TITLE_COLUMNS * LIGHTS_OUT_TITLE_ROWS],
        exit_dialog: bool,
    },
    Board {
        cells: [Option<bool>; 36],
        overlay: LightsOutOverlay,
    },
}

pub use crate::bios_color::{FrameOwner, LAUNCH_CARRY_FRAMES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BiosColorScene {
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

pub fn bios_color_supported(bios: BiosInfo) -> bool {
    bios.internal_crc == INTERNAL_CRC && bios.kernel_crc == KERNEL_CRC
}

/// The BIOS scene for a frame of unknown ownership; only the exact menu and
/// logo signatures are recognised.
pub fn bios_color_scene(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
) -> Option<BiosColorScene> {
    bios_color_scene_for_owner(framebuffer, bios, FrameOwner::Unknown)
}

/// The BIOS scene for a frame produced by `owner`. Every BIOS-owned frame on
/// a supported BIOS has a scene; cartridge-owned frames never do.
pub fn bios_color_scene_for_owner(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
    owner: FrameOwner,
) -> Option<BiosColorScene> {
    if !bios_color_supported(bios) || owner == FrameOwner::Cartridge {
        return None;
    }

    if bios_menu_visible(framebuffer) {
        Some(BiosColorScene::MainMenu)
    } else if signature_matches(framebuffer, &LOGO_SIGNATURE, LOGO_SIGNATURE_MIN_MATCHES) {
        Some(BiosColorScene::StartupLogo)
    } else if owner != FrameOwner::Bios {
        None
    } else if let Some(app) = crate::bios_color::app_scene(framebuffer) {
        Some(app)
    } else if crate::bios_color::intro_frame(framebuffer) {
        Some(BiosColorScene::Intro)
    } else {
        Some(BiosColorScene::BiosUi)
    }
}

/// Whether the main menu's exact signature matches.
pub(crate) fn bios_menu_visible(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> bool {
    signature_matches(framebuffer, &MENU_SIGNATURE, MENU_SIGNATURE_MIN_MATCHES)
}

pub fn framebuffer_rgba_with_bios_color(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
    enabled: bool,
) -> Vec<u8> {
    framebuffer_rgba_with_effects(framebuffer, bios, enabled, false)
}

pub fn framebuffer_rgba_with_effects(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
    bios_color_enabled: bool,
    lights_out_color_enabled: bool,
) -> Vec<u8> {
    framebuffer_rgba_with_owner(
        framebuffer,
        bios,
        FrameOwner::Unknown,
        bios_color_enabled,
        lights_out_color_enabled,
    )
}

/// As [`framebuffer_rgba_with_effects`] for a frame whose producer is known.
pub fn framebuffer_rgba_with_owner(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
    owner: FrameOwner,
    bios_color_enabled: bool,
    lights_out_color_enabled: bool,
) -> Vec<u8> {
    let scene = bios_color_enabled
        .then(|| bios_color_scene_for_owner(framebuffer, bios, owner))
        .flatten();
    let lights_out_scene = (scene.is_none() && lights_out_color_enabled)
        .then(|| lights_out_color_scene(framebuffer, bios))
        .flatten();
    framebuffer_rgba_for_scenes(framebuffer, scene, lights_out_scene)
}

pub fn lights_out_color_scene(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
) -> Option<LightsOutScene> {
    if !bios_color_supported(bios) {
        return None;
    }

    detect_lights_out_scene(framebuffer, &LIGHTS_OUT_SIGNATURES)
}

fn framebuffer_rgba_for_scenes(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios_scene: Option<BiosColorScene>,
    lights_out_scene: Option<LightsOutScene>,
) -> Vec<u8> {
    if let Some(scene) = bios_scene {
        return crate::bios_color::bios_scene_rgba(framebuffer, scene);
    }
    let mut output = Vec::with_capacity(FRAMEBUFFER_SIZE * 4);
    let button_faces = lights_out_scene
        .as_ref()
        .and_then(|scene| lights_out_button_faces(framebuffer, scene));
    for (index, &pen) in framebuffer.iter().enumerate() {
        let x = index % SCREEN_WIDTH;
        let y = index / SCREEN_WIDTH;
        let face = button_faces.as_ref().is_some_and(|faces| faces[index]);
        let [r, g, b] = match &lights_out_scene {
            Some(scene) => lights_out_pixel(x, y, pen, scene, face),
            None => PENS[pen as usize],
        };
        output.extend_from_slice(&[r, g, b, 0xFF]);
    }
    output
}

/// Colours the last BIOS-owned frame and copies its columns that a freshly
/// launched cartridge has not redrawn yet into `rgba`.
pub(crate) fn carry_launch_columns(
    rgba: &mut [u8],
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    last_bios: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
) {
    if let Some(scene) = bios_color_scene_for_owner(last_bios, bios, FrameOwner::Bios) {
        let last_rgba = crate::bios_color::bios_scene_rgba(last_bios, scene);
        crate::bios_color::carry_launch_columns(rgba, framebuffer, last_bios, &last_rgba);
    }
}

pub(crate) fn menu_icon_region(x: usize, y: usize) -> usize {
    let column = match x {
        0..=65 => 0,
        66..=132 => 1,
        _ => 2,
    };
    column + if y >= 80 { 3 } else { 0 }
}

fn signature_matches(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    signature: &[SignatureBlock],
    minimum_matches: usize,
) -> bool {
    signature
        .iter()
        .filter(|&&(x, y, expected)| block_crc(framebuffer, x, y) == expected)
        .count()
        >= minimum_matches
}

fn block_crc(framebuffer: &[u8; FRAMEBUFFER_SIZE], x: usize, y: usize) -> u32 {
    let mut block = [0; SIGNATURE_BLOCK_SIZE * SIGNATURE_BLOCK_SIZE];
    for row in 0..SIGNATURE_BLOCK_SIZE {
        let source = (y + row) * SCREEN_WIDTH + x;
        let target = row * SIGNATURE_BLOCK_SIZE;
        block[target..target + SIGNATURE_BLOCK_SIZE]
            .copy_from_slice(&framebuffer[source..source + SIGNATURE_BLOCK_SIZE]);
    }
    crc32(&block)
}

fn detect_lights_out_scene(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    signatures: &LightsOutSignatures,
) -> Option<LightsOutScene> {
    if lights_out_board_anchor_matches(framebuffer, signatures.board_anchor) {
        let overlay = if lights_out_exit_dialog_visible(framebuffer) {
            LightsOutOverlay::ExitDialog
        } else if small_signature_matches(
            framebuffer,
            signatures.keypad,
            LIGHTS_OUT_KEYPAD_SIGNATURE_MIN_MATCHES.min(signatures.keypad.len()),
        ) {
            LightsOutOverlay::Keypad
        } else {
            LightsOutOverlay::None
        };
        let occlusion = overlay.rect();
        let cells = std::array::from_fn(|cell| {
            let (x0, y0) = lights_out_cell_origin(LIGHTS_OUT_BOARD_X, LIGHTS_OUT_BOARD_Y, 6, cell);
            classify_lights_out_cell(framebuffer, x0, y0, occlusion)
        });
        return Some(LightsOutScene::Board { cells, overlay });
    }

    if crc32(framebuffer) == signatures.copyright_crc {
        return Some(LightsOutScene::Copyright);
    }

    lights_out_title_scene(framebuffer)
}

fn lights_out_board_anchor_matches(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    anchor: &[SignatureBlock],
) -> bool {
    // The panel separator: two pen-1 columns and a pen-4 highlight. The exit
    // dialog crosses it between rows 40 and 120.
    let separator = (4..40).chain(121..157).all(|y| {
        let row = y * SCREEN_WIDTH;
        framebuffer[row + 156] == 1 && framebuffer[row + 157] == 1 && framebuffer[row + 158] == 4
    });
    separator && small_signature_matches(framebuffer, anchor, anchor.len())
}

fn lights_out_exit_dialog_visible(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> bool {
    let rect = LIGHTS_OUT_EXIT_DIALOG;
    let width = LIGHTS_OUT_EXIT_DIALOG_FRAME_WIDTH;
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
                if framebuffer[y * SCREEN_WIDTH + x] == 0 {
                    dark_pixels += 1;
                }
            }
        }
    }
    dark_pixels * 100 >= frame_pixels * LIGHTS_OUT_EXIT_DIALOG_FRAME_MIN_PERCENT
}

fn lights_out_title_scene(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> Option<LightsOutScene> {
    let exit_dialog = lights_out_exit_dialog_visible(framebuffer);
    let cells: [Option<bool>; LIGHTS_OUT_TITLE_COLUMNS * LIGHTS_OUT_TITLE_ROWS] =
        std::array::from_fn(|cell| {
            let (x0, y0) = lights_out_cell_origin(
                LIGHTS_OUT_TITLE_X,
                LIGHTS_OUT_TITLE_Y,
                LIGHTS_OUT_TITLE_COLUMNS,
                cell,
            );
            let tile = Rect {
                left: x0,
                top: y0,
                right: x0 + LIGHTS_OUT_CELL_SIZE - 1,
                bottom: y0 + LIGHTS_OUT_CELL_SIZE - 1,
            };
            if exit_dialog && tile.intersects(LIGHTS_OUT_EXIT_DIALOG) {
                return None;
            }
            // Title buttons sit on a pen-1 background, which also shows in
            // their chamfered corners; this rejects tiles partly covered by
            // the logo, whose letters look like lit buttons.
            let last = LIGHTS_OUT_CELL_SIZE - 1;
            let gaps = [
                (x0 - 1, y0 + 11),
                (x0 + LIGHTS_OUT_CELL_SIZE, y0 + 11),
                (x0 + 11, y0 - 1),
                (x0 + 11, y0 + LIGHTS_OUT_CELL_SIZE),
                (x0, y0),
                (x0 + last, y0),
                (x0, y0 + last),
                (x0 + last, y0 + last),
            ];
            if gaps
                .iter()
                .any(|&(x, y)| framebuffer[y * SCREEN_WIDTH + x] != LIGHTS_OUT_TITLE_GAP_PEN)
            {
                return None;
            }
            let lit = classify_lights_out_cell(framebuffer, x0, y0, None)?;
            lights_out_title_interior_is_solid(framebuffer, x0, y0, lit).then_some(lit)
        });
    (cells.iter().flatten().count() >= LIGHTS_OUT_TITLE_MIN_CELLS)
        .then_some(LightsOutScene::Title { cells, exit_dialog })
}

/// The dropping title logo can frame a tile with its dark outline and fill
/// the sample with a letter, so title buttons must also have a solid face.
fn lights_out_title_interior_is_solid(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    x0: usize,
    y0: usize,
    lit: bool,
) -> bool {
    let (xs, ys, pen) = if lit {
        (3..18, 3..18, 4)
    } else {
        (7..20, 6..19, 0)
    };
    let area = xs.len() * ys.len();
    let solid = ys
        .flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|&(x, y)| framebuffer[(y0 + y) * SCREEN_WIDTH + x0 + x] == pen)
        .count();
    solid * 100 >= area * LIGHTS_OUT_TITLE_INTERIOR_MIN_PERCENT
}

fn lights_out_cell_origin(
    origin_x: usize,
    origin_y: usize,
    columns: usize,
    cell: usize,
) -> (usize, usize) {
    (
        origin_x + cell % columns * LIGHTS_OUT_CELL_PITCH,
        origin_y + cell / columns * LIGHTS_OUT_CELL_PITCH,
    )
}

fn small_signature_matches(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    signature: &[SignatureBlock],
    minimum_matches: usize,
) -> bool {
    signature
        .iter()
        .filter(|&&(x, y, expected)| small_block_crc(framebuffer, x, y) == expected)
        .count()
        >= minimum_matches
}

fn small_block_crc(framebuffer: &[u8; FRAMEBUFFER_SIZE], x: usize, y: usize) -> u32 {
    let mut block = [0; SMALL_SIGNATURE_BLOCK_SIZE * SMALL_SIGNATURE_BLOCK_SIZE];
    for row in 0..SMALL_SIGNATURE_BLOCK_SIZE {
        let source = (y + row) * SCREEN_WIDTH + x;
        let target = row * SMALL_SIGNATURE_BLOCK_SIZE;
        block[target..target + SMALL_SIGNATURE_BLOCK_SIZE]
            .copy_from_slice(&framebuffer[source..source + SMALL_SIGNATURE_BLOCK_SIZE]);
    }
    crc32(&block)
}

fn classify_lights_out_cell(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    x0: usize,
    y0: usize,
    occlusion: Option<Rect>,
) -> Option<bool> {
    let sample =
        LIGHTS_OUT_CELL_SAMPLE_OFFSET..LIGHTS_OUT_CELL_SAMPLE_OFFSET + LIGHTS_OUT_CELL_SAMPLE_SIZE;
    let mut border_visible = 0;
    let mut border_dark = 0;
    let mut sample_visible = 0;
    let mut lit_pixels = 0;
    let mut unlit_pixels = 0;
    for y in 0..LIGHTS_OUT_CELL_SIZE {
        for x in 0..LIGHTS_OUT_CELL_SIZE {
            if occlusion.is_some_and(|rect| rect.contains(x0 + x, y0 + y)) {
                continue;
            }
            let pen = framebuffer[(y0 + y) * SCREEN_WIDTH + x0 + x];
            if x < LIGHTS_OUT_CELL_BORDER_WIDTH
                || y < LIGHTS_OUT_CELL_BORDER_WIDTH
                || x >= LIGHTS_OUT_CELL_SIZE - LIGHTS_OUT_CELL_BORDER_WIDTH
                || y >= LIGHTS_OUT_CELL_SIZE - LIGHTS_OUT_CELL_BORDER_WIDTH
            {
                border_visible += 1;
                border_dark += usize::from(pen == 0);
            }
            if sample.contains(&x) && sample.contains(&y) {
                sample_visible += 1;
                match pen {
                    4 => lit_pixels += 1,
                    0 => unlit_pixels += 1,
                    _ => {}
                }
            }
        }
    }

    // A fully visible button needs the original 90-pixel dark border; covered
    // buttons need the same density over whatever border remains visible.
    if sample_visible < LIGHTS_OUT_CELL_SAMPLE_MIN_VISIBLE
        || border_dark < LIGHTS_OUT_CELL_PARTIAL_BORDER_MIN_PIXELS
        || border_dark * LIGHTS_OUT_CELL_BORDER_PIXELS
            < LIGHTS_OUT_CELL_BORDER_MIN_PIXELS * border_visible
    {
        return None;
    }
    let sample_area = LIGHTS_OUT_CELL_SAMPLE_SIZE * LIGHTS_OUT_CELL_SAMPLE_SIZE;
    if lit_pixels * sample_area >= LIGHTS_OUT_LIT_MIN_PIXELS * sample_visible {
        Some(true)
    } else if unlit_pixels * sample_area >= LIGHTS_OUT_UNLIT_MIN_PIXELS * sample_visible {
        Some(false)
    } else {
        None
    }
}

fn lights_out_in_panel_buttons(x: usize, y: usize) -> bool {
    LIGHTS_OUT_PANEL_X.contains(&x)
        && (1..SCREEN_HEIGHT).contains(&y)
        && !LIGHTS_OUT_PANEL_LABEL_Y.contains(&y)
}

/// Marks pen-4 panel pixels sealed inside a button outline. The panel
/// background and the button faces share pen 4, so they are told apart by
/// flood-filling the background in from the edges of the button area.
fn lights_out_button_faces(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    scene: &LightsOutScene,
) -> Option<Vec<bool>> {
    let LightsOutScene::Board { overlay, .. } = scene else {
        return None;
    };
    let overlay = overlay.rect();
    let in_area = |x: usize, y: usize| {
        lights_out_in_panel_buttons(x, y) && !overlay.is_some_and(|rect| rect.contains(x, y))
    };
    let open = |x: usize, y: usize| in_area(x, y) && framebuffer[y * SCREEN_WIDTH + x] == 4;

    let mut background = vec![false; FRAMEBUFFER_SIZE];
    let mut stack = Vec::new();
    for y in 0..SCREEN_HEIGHT {
        for x in LIGHTS_OUT_PANEL_X {
            let on_edge = !in_area(x - 1, y)
                || !in_area(x + 1, y)
                || y == 0
                || y + 1 == SCREEN_HEIGHT
                || !in_area(x, y - 1)
                || !in_area(x, y + 1);
            if on_edge && open(x, y) {
                background[y * SCREEN_WIDTH + x] = true;
                stack.push((x, y));
            }
        }
    }
    while let Some((x, y)) = stack.pop() {
        for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
            if ny < SCREEN_HEIGHT && open(nx, ny) && !background[ny * SCREEN_WIDTH + nx] {
                background[ny * SCREEN_WIDTH + nx] = true;
                stack.push((nx, ny));
            }
        }
    }

    let mut faces = vec![false; FRAMEBUFFER_SIZE];
    for y in 0..SCREEN_HEIGHT {
        for x in LIGHTS_OUT_PANEL_X {
            let index = y * SCREEN_WIDTH + x;
            faces[index] = open(x, y) && !background[index];
        }
    }
    Some(faces)
}

fn lights_out_pixel(x: usize, y: usize, pen: u8, scene: &LightsOutScene, face: bool) -> [u8; 3] {
    let pen = pen as usize;
    match scene {
        LightsOutScene::Copyright => {
            if y < LIGHTS_OUT_COPYRIGHT_HEADING_BOTTOM {
                LIGHTS_OUT_COPYRIGHT_HEADING_PALETTE[pen]
            } else {
                LIGHTS_OUT_COPYRIGHT_TEXT_PALETTE[pen]
            }
        }
        LightsOutScene::Title { cells, exit_dialog } => {
            if *exit_dialog && LIGHTS_OUT_EXIT_DIALOG.contains(x, y) {
                return LIGHTS_OUT_DIALOG_PALETTE[pen];
            }
            let cell = lights_out_cell_at(
                x,
                y,
                LIGHTS_OUT_TITLE_X,
                LIGHTS_OUT_TITLE_Y,
                LIGHTS_OUT_TITLE_COLUMNS,
                LIGHTS_OUT_TITLE_ROWS,
            );
            match cell.and_then(|cell| cells[cell]) {
                Some(lit) => lights_out_button_palette(lit)[pen],
                None => LIGHTS_OUT_TITLE_PALETTE[pen],
            }
        }
        LightsOutScene::Board { cells, overlay } => {
            if overlay.rect().is_some_and(|rect| rect.contains(x, y)) {
                return match overlay {
                    LightsOutOverlay::Keypad => LIGHTS_OUT_KEYPAD_PALETTE[pen],
                    _ => LIGHTS_OUT_DIALOG_PALETTE[pen],
                };
            }
            let cell = lights_out_cell_at(x, y, LIGHTS_OUT_BOARD_X, LIGHTS_OUT_BOARD_Y, 6, 6);
            if let Some(lit) = cell.and_then(|cell| cells[cell]) {
                return lights_out_button_palette(lit)[pen];
            }
            if pen == 4 && lights_out_outside_frame_corner(x, y) {
                LIGHTS_OUT_BODY_PALETTE[0]
            } else if pen == 4
                && LIGHTS_OUT_PANEL_GAP_X.contains(&x)
                && (1..SCREEN_HEIGHT - 2).contains(&y)
            {
                LIGHTS_OUT_CONTROL_PALETTE[4]
            } else if face {
                LIGHTS_OUT_CONTROL_FACE
            } else if lights_out_in_panel_buttons(x, y) {
                LIGHTS_OUT_CONTROL_PALETTE[pen]
            } else if LIGHTS_OUT_PANEL_X.contains(&x) && LIGHTS_OUT_PANEL_LABEL_Y.contains(&y) {
                LIGHTS_OUT_PANEL_LABEL_PALETTE[pen]
            } else {
                LIGHTS_OUT_BODY_PALETTE[pen]
            }
        }
    }
}

/// Pixels beyond the rounded corners of the board's outer frame, which take
/// the frame outline colour instead of the surround or panel colour.
fn lights_out_outside_frame_corner(x: usize, y: usize) -> bool {
    // Exterior width of each corner row, counted from the screen edge.
    const LEFT: [usize; 6] = [6, 4, 2, 2, 1, 1];
    const RIGHT: [usize; 4] = [5, 3, 1, 1];
    let from_bottom = SCREEN_HEIGHT - 1 - y;
    let from_right = SCREEN_WIDTH - 1 - x;
    let within = |widths: &[usize], row: usize, column: usize| {
        widths.get(row).is_some_and(|&width| column < width)
    };
    within(&LEFT, y.min(from_bottom), x) || within(&RIGHT, y.min(from_bottom), from_right)
}

fn lights_out_button_palette(lit: bool) -> &'static [[u8; 3]; 5] {
    if lit {
        &LIGHTS_OUT_LIT_PALETTE
    } else {
        &LIGHTS_OUT_UNLIT_PALETTE
    }
}

/// The grid cell whose chamfered button art covers `(x, y)`.
fn lights_out_cell_at(
    x: usize,
    y: usize,
    origin_x: usize,
    origin_y: usize,
    columns: usize,
    rows: usize,
) -> Option<usize> {
    let tile_x = x.checked_sub(origin_x)?;
    let tile_y = y.checked_sub(origin_y)?;
    let column = tile_x / LIGHTS_OUT_CELL_PITCH;
    let row = tile_y / LIGHTS_OUT_CELL_PITCH;
    (column < columns
        && row < rows
        && lights_out_button_contains(
            tile_x % LIGHTS_OUT_CELL_PITCH,
            tile_y % LIGHTS_OUT_CELL_PITCH,
        ))
    .then_some(row * columns + column)
}

fn lights_out_button_contains(x: usize, y: usize) -> bool {
    let inset = match y {
        0 | 22 => 3,
        1 | 21 => 2,
        2 | 20 => 1,
        3..=19 => 0,
        _ => return false,
    };
    (inset..LIGHTS_OUT_CELL_SIZE - inset).contains(&x)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            framebuffer_rgba_with_bios_color(&framebuffer, known_bios_info(), false),
            expected
        );
        assert_eq!(
            framebuffer_rgba_with_bios_color(&framebuffer, known_bios_info(), true),
            expected
        );
        assert_eq!(
            framebuffer_rgba_with_effects(&framebuffer, known_bios_info(), false, true),
            expected
        );
        assert_eq!(bios_color_scene(&framebuffer, known_bios_info()), None);
    }

    #[test]
    fn unknown_bios_never_matches_a_colour_scene() {
        let framebuffer = Box::new([0; FRAMEBUFFER_SIZE]);
        let unknown = BiosInfo {
            internal_crc: INTERNAL_CRC ^ 1,
            kernel_crc: KERNEL_CRC,
        };

        assert!(!bios_color_supported(unknown));
        assert_eq!(bios_color_scene(&framebuffer, unknown), None);
        assert_eq!(
            framebuffer_rgba_with_bios_color(&framebuffer, unknown, true),
            framebuffer_rgba_with_bios_color(&framebuffer, unknown, false)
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

    type Frame = Box<[u8; FRAMEBUFFER_SIZE]>;

    fn draw_button(framebuffer: &mut [u8; FRAMEBUFFER_SIZE], x0: usize, y0: usize, lit: bool) {
        for y in 0..LIGHTS_OUT_CELL_SIZE {
            for x in 0..LIGHTS_OUT_CELL_SIZE {
                let border = x < 2
                    || y < 2
                    || x >= LIGHTS_OUT_CELL_SIZE - 2
                    || y >= LIGHTS_OUT_CELL_SIZE - 2;
                framebuffer[(y0 + y) * SCREEN_WIDTH + x0 + x] = if border || !lit { 0 } else { 4 };
            }
        }
    }

    fn board_origin(cell: usize) -> (usize, usize) {
        lights_out_cell_origin(LIGHTS_OUT_BOARD_X, LIGHTS_OUT_BOARD_Y, 6, cell)
    }

    fn pixel(output: &[u8], x: usize, y: usize) -> [u8; 4] {
        let start = (y * SCREEN_WIDTH + x) * 4;
        output[start..start + 4].try_into().unwrap()
    }

    fn rgba(rgb: [u8; 3]) -> [u8; 4] {
        [rgb[0], rgb[1], rgb[2], 0xFF]
    }

    fn synthetic_board_frame() -> (Frame, [bool; 36], [SignatureBlock; 5]) {
        let mut framebuffer = Box::new([4; FRAMEBUFFER_SIZE]);
        let cells = std::array::from_fn(|index| index % 2 == 0);
        for (cell, &lit) in cells.iter().enumerate() {
            let (x0, y0) = board_origin(cell);
            draw_button(&mut framebuffer, x0, y0, lit);
        }
        for y in 0..SCREEN_HEIGHT {
            framebuffer[y * SCREEN_WIDTH + 156] = 1;
            framebuffer[y * SCREEN_WIDTH + 157] = 1;
        }
        for &(x, y, _) in &LIGHTS_OUT_BOARD_ANCHOR {
            for row in 0..SMALL_SIGNATURE_BLOCK_SIZE {
                for column in 0..SMALL_SIGNATURE_BLOCK_SIZE {
                    framebuffer[(y + row) * SCREEN_WIDTH + x + column] =
                        u8::from((row + column) % 2 == 0);
                }
            }
        }
        let anchor =
            LIGHTS_OUT_BOARD_ANCHOR.map(|(x, y, _)| (x, y, small_block_crc(&framebuffer, x, y)));
        (framebuffer, cells, anchor)
    }

    fn signatures<'a>(
        anchor: &'a [SignatureBlock],
        keypad: &'a [SignatureBlock],
    ) -> LightsOutSignatures<'a> {
        LightsOutSignatures {
            copyright_crc: LIGHTS_OUT_COPYRIGHT_CRC,
            board_anchor: anchor,
            keypad,
        }
    }

    fn board_cells(scene: Option<LightsOutScene>) -> ([Option<bool>; 36], LightsOutOverlay) {
        match scene {
            Some(LightsOutScene::Board { cells, overlay }) => (cells, overlay),
            other => panic!("expected a board scene, got {other:?}"),
        }
    }

    #[test]
    fn lights_out_board_requires_the_panel_anchor_and_separator() {
        let (framebuffer, expected, anchor) = synthetic_board_frame();
        let signatures = signatures(&anchor, &LIGHTS_OUT_KEYPAD_SIGNATURE);
        let (cells, overlay) = board_cells(detect_lights_out_scene(&framebuffer, &signatures));
        assert_eq!(cells, expected.map(Some));
        assert_eq!(overlay, LightsOutOverlay::None);

        let mut missing_label = framebuffer.clone();
        missing_label[28 * SCREEN_WIDTH + 176] ^= 1;
        assert_eq!(detect_lights_out_scene(&missing_label, &signatures), None);

        let mut missing_separator = framebuffer.clone();
        missing_separator[130 * SCREEN_WIDTH + 157] = 4;
        assert_eq!(
            detect_lights_out_scene(&missing_separator, &signatures),
            None
        );
    }

    #[test]
    fn lights_out_cleared_or_ambiguous_cells_are_unknown_without_hiding_the_board() {
        let (mut framebuffer, expected, anchor) = synthetic_board_frame();
        let signatures = signatures(&anchor, &LIGHTS_OUT_KEYPAD_SIGNATURE);
        let (x0, y0) = board_origin(0);
        for y in y0..y0 + LIGHTS_OUT_CELL_SIZE {
            for x in x0..x0 + LIGHTS_OUT_CELL_SIZE {
                framebuffer[y * SCREEN_WIDTH + x] = 4;
            }
        }
        let (x1, y1) = board_origin(7);
        for y in y1 + 7..y1 + 15 {
            for x in x1 + 7..x1 + 15 {
                framebuffer[y * SCREEN_WIDTH + x] = 2;
            }
        }

        let scene = detect_lights_out_scene(&framebuffer, &signatures);
        let (cells, _) = board_cells(scene);
        for (cell, &state) in cells.iter().enumerate() {
            let expected = (cell != 0 && cell != 7).then_some(expected[cell]);
            assert_eq!(state, expected, "cell {cell}");
        }
        let output = framebuffer_rgba_for_scenes(&framebuffer, None, scene);
        assert_eq!(
            pixel(&output, x0 + 11, y0 + 11),
            rgba(LIGHTS_OUT_BODY_PALETTE[4])
        );
        assert_eq!(
            pixel(&output, x1 + 10, y1 + 10),
            rgba(LIGHTS_OUT_BODY_PALETTE[2])
        );
    }

    #[test]
    fn lights_out_panel_button_faces_are_lit_apart_from_the_background() {
        let (mut framebuffer, _, anchor) = synthetic_board_frame();
        // A button outline at (165..=190, 60..=70) with a pen-4 face.
        for y in 60..=70 {
            for x in 165..=190 {
                let edge = y == 60 || y == 70 || x == 165 || x == 190;
                framebuffer[y * SCREEN_WIDTH + x] = if edge { 0 } else { 4 };
            }
        }
        let scene = detect_lights_out_scene(
            &framebuffer,
            &signatures(&anchor, &LIGHTS_OUT_KEYPAD_SIGNATURE),
        );
        let output = framebuffer_rgba_for_scenes(&framebuffer, None, scene);

        assert_eq!(pixel(&output, 175, 65), rgba(LIGHTS_OUT_CONTROL_FACE));
        assert_eq!(pixel(&output, 165, 65), rgba(LIGHTS_OUT_CONTROL_PALETTE[0]));
        assert_eq!(pixel(&output, 175, 80), rgba(LIGHTS_OUT_CONTROL_PALETTE[4]));
    }

    #[test]
    fn lights_out_palette_covers_the_screen_and_each_button_without_drift() {
        let (mut framebuffer, cells, anchor) = synthetic_board_frame();
        for y in [20, 64] {
            framebuffer[y * SCREEN_WIDTH + 160] = 1;
        }
        let scene = detect_lights_out_scene(
            &framebuffer,
            &signatures(&anchor, &LIGHTS_OUT_KEYPAD_SIGNATURE),
        );
        let output = framebuffer_rgba_for_scenes(&framebuffer, None, scene);

        assert_eq!(pixel(&output, 17, 18), [0xFF, 0x8A, 0x96, 0xFF]);
        assert_eq!(pixel(&output, 43, 18), [0x22, 0x22, 0x2C, 0xFF]);
        assert_eq!(pixel(&output, 160, 64), rgba(LIGHTS_OUT_CONTROL_PALETTE[1]));
        assert_eq!(pixel(&output, 160, 80), rgba(LIGHTS_OUT_CONTROL_PALETTE[4]));
        assert_eq!(
            pixel(&output, 160, 20),
            rgba(LIGHTS_OUT_CONTROL_PALETTE[1]),
            "setup buttons"
        );
        assert_eq!(
            pixel(&output, 160, 30),
            rgba(LIGHTS_OUT_PANEL_LABEL_PALETTE[1]),
            "panel label"
        );
        for (cell, &lit) in cells.iter().enumerate() {
            let (x, y) = board_origin(cell);
            let (border, center) = if lit {
                ([0x19, 0x0C, 0x11, 0xFF], [0xFF, 0x8A, 0x96, 0xFF])
            } else {
                ([0x22, 0x22, 0x2C, 0xFF], [0x22, 0x22, 0x2C, 0xFF])
            };
            assert_eq!(pixel(&output, x + 11, y + 11), center, "cell {cell}");
            for (dx, dy) in [(0, 10), (22, 10), (3, 0), (19, 22)] {
                assert_eq!(pixel(&output, x + dx, y + dy), border, "cell {cell}");
            }
            assert_eq!(pixel(&output, x, y), [0x13, 0x14, 0x18, 0xFF]);
            assert_eq!(pixel(&output, x + 23, y + 10), [0xA4, 0xA6, 0xA6, 0xFF]);
        }
        assert_eq!(output.len(), FRAMEBUFFER_SIZE * 4);
    }

    #[test]
    fn lights_out_frame_corners_outside_the_rounded_frame_are_dark() {
        let (framebuffer, _, anchor) = synthetic_board_frame();
        let scene = detect_lights_out_scene(
            &framebuffer,
            &signatures(&anchor, &LIGHTS_OUT_KEYPAD_SIGNATURE),
        );
        let output = framebuffer_rgba_for_scenes(&framebuffer, None, scene);
        let outline = rgba(LIGHTS_OUT_BODY_PALETTE[0]);
        for (x, y) in [(0, 0), (5, 0), (1, 3), (0, 5), (0, 159), (5, 159), (0, 154)] {
            assert_eq!(pixel(&output, x, y), outline, "left ({x}, {y})");
        }
        for (x, y) in [
            (195, 0),
            (199, 0),
            (197, 1),
            (199, 3),
            (195, 159),
            (199, 156),
        ] {
            assert_eq!(pixel(&output, x, y), outline, "right ({x}, {y})");
        }
        assert_eq!(pixel(&output, 6, 0), rgba(LIGHTS_OUT_BODY_PALETTE[4]));
        assert_eq!(pixel(&output, 0, 6), rgba(LIGHTS_OUT_BODY_PALETTE[4]));
        assert_eq!(pixel(&output, 199, 4), rgba(LIGHTS_OUT_BODY_PALETTE[4]));
        assert_eq!(pixel(&output, 194, 0), rgba(LIGHTS_OUT_BODY_PALETTE[4]));
    }

    #[test]
    fn lights_out_panel_gap_matches_the_panel_background() {
        let (framebuffer, _, anchor) = synthetic_board_frame();
        let scene = detect_lights_out_scene(
            &framebuffer,
            &signatures(&anchor, &LIGHTS_OUT_KEYPAD_SIGNATURE),
        );
        let output = framebuffer_rgba_for_scenes(&framebuffer, None, scene);
        let panel = rgba(LIGHTS_OUT_CONTROL_PALETTE[4]);
        for y in [1, 80, 157] {
            assert_eq!(pixel(&output, 158, y), panel, "y {y}");
            assert_eq!(pixel(&output, 159, y), panel, "y {y}");
        }
        assert_eq!(pixel(&output, 155, 80), rgba(LIGHTS_OUT_BODY_PALETTE[4]));
        assert_eq!(pixel(&output, 158, 158), rgba(LIGHTS_OUT_BODY_PALETTE[4]));
    }

    #[test]
    fn lights_out_each_cell_can_change_between_lit_and_unlit() {
        let (mut framebuffer, initial_cells, anchor) = synthetic_board_frame();
        let signatures = signatures(&anchor, &LIGHTS_OUT_KEYPAD_SIGNATURE);
        let expected_cells = initial_cells.map(|lit| !lit);
        for (cell, &lit) in expected_cells.iter().enumerate() {
            let (x0, y0) = board_origin(cell);
            draw_button(&mut framebuffer, x0, y0, lit);
        }

        let scene = detect_lights_out_scene(&framebuffer, &signatures);
        assert_eq!(board_cells(scene).0, expected_cells.map(Some));
        let output = framebuffer_rgba_for_scenes(&framebuffer, None, scene);
        for (cell, &lit) in expected_cells.iter().enumerate() {
            let (x, y) = board_origin(cell);
            let expected = if lit {
                [0xFF, 0x8A, 0x96, 0xFF]
            } else {
                [0x22, 0x22, 0x2C, 0xFF]
            };
            assert_eq!(pixel(&output, x + 10, y + 10), expected, "cell {cell}");
        }
    }

    #[test]
    fn lights_out_exit_dialog_is_coloured_and_hides_covered_cells() {
        let (mut framebuffer, expected, anchor) = synthetic_board_frame();
        let rect = LIGHTS_OUT_EXIT_DIALOG;
        for y in rect.top..=rect.bottom {
            for x in rect.left..=rect.right {
                let frame = x < rect.left + 4
                    || x > rect.right - 4
                    || y < rect.top + 4
                    || y > rect.bottom - 4;
                framebuffer[y * SCREEN_WIDTH + x] = if frame { 0 } else { 4 };
            }
        }
        let scene = detect_lights_out_scene(
            &framebuffer,
            &signatures(&anchor, &LIGHTS_OUT_KEYPAD_SIGNATURE),
        );
        let (cells, overlay) = board_cells(scene);
        assert_eq!(overlay, LightsOutOverlay::ExitDialog);
        for (cell, &state) in cells.iter().enumerate() {
            let visible_row = cell / 6 == 0 || cell / 6 == 5;
            assert_eq!(state, visible_row.then_some(expected[cell]), "cell {cell}");
        }
        let output = framebuffer_rgba_for_scenes(&framebuffer, None, scene);
        assert_eq!(pixel(&output, 90, 80), rgba(LIGHTS_OUT_DIALOG_PALETTE[4]));
        assert_eq!(pixel(&output, 9, 41), rgba(LIGHTS_OUT_DIALOG_PALETTE[0]));
        assert_eq!(pixel(&output, 17, 18), [0xFF, 0x8A, 0x96, 0xFF]);
    }

    #[test]
    fn lights_out_keypad_is_coloured_and_partly_covered_cells_stay_classified() {
        let (mut framebuffer, expected, anchor) = synthetic_board_frame();
        let rect = LIGHTS_OUT_KEYPAD;
        for y in rect.top..=rect.bottom {
            for x in rect.left..=rect.right {
                framebuffer[y * SCREEN_WIDTH + x] = u8::from((x + y) % 3 == 0) * 2;
            }
        }
        let keypad = LIGHTS_OUT_KEYPAD_SIGNATURE
            .map(|(x, y, _)| (x, y, small_block_crc(&framebuffer, x, y)));
        let scene = detect_lights_out_scene(&framebuffer, &signatures(&anchor, &keypad));
        let (cells, overlay) = board_cells(scene);
        assert_eq!(overlay, LightsOutOverlay::Keypad);
        assert_eq!(
            cells[2],
            Some(expected[2]),
            "top strip of the cell is visible"
        );
        assert_eq!(cells[9], None, "fully covered");
        assert_eq!(cells[0], Some(expected[0]));

        let output = framebuffer_rgba_for_scenes(&framebuffer, None, scene);
        assert_eq!(pixel(&output, 62, 17), rgba(LIGHTS_OUT_KEYPAD_PALETTE[0]));
        assert_eq!(pixel(&output, 63, 18), rgba(LIGHTS_OUT_KEYPAD_PALETTE[2]));
    }

    fn synthetic_title_frame() -> (Frame, [bool; 48]) {
        let mut framebuffer = Box::new([LIGHTS_OUT_TITLE_GAP_PEN; FRAMEBUFFER_SIZE]);
        let cells = std::array::from_fn(|index| index % 3 == 0);
        for (cell, &lit) in cells.iter().enumerate() {
            let (x0, y0) = lights_out_cell_origin(LIGHTS_OUT_TITLE_X, LIGHTS_OUT_TITLE_Y, 8, cell);
            draw_button(&mut framebuffer, x0, y0, lit);
            for (dx, dy) in [(0, 0), (22, 0), (0, 22), (22, 22)] {
                framebuffer[(y0 + dy) * SCREEN_WIDTH + x0 + dx] = LIGHTS_OUT_TITLE_GAP_PEN;
            }
        }
        (framebuffer, cells)
    }

    #[test]
    fn lights_out_title_grid_is_coloured_and_logo_covered_cells_are_unknown() {
        let (mut framebuffer, expected) = synthetic_title_frame();
        let signatures = signatures(&LIGHTS_OUT_BOARD_ANCHOR, &LIGHTS_OUT_KEYPAD_SIGNATURE);
        let scene = detect_lights_out_scene(&framebuffer, &signatures);
        assert_eq!(
            scene,
            Some(LightsOutScene::Title {
                cells: expected.map(Some),
                exit_dialog: false
            })
        );

        // A logo letter bridging the gap beside a lit-looking tile.
        framebuffer[(LIGHTS_OUT_TITLE_Y + 11) * SCREEN_WIDTH + LIGHTS_OUT_TITLE_X + 23] = 4;
        let scene = detect_lights_out_scene(&framebuffer, &signatures);
        let Some(LightsOutScene::Title { cells, .. }) = scene else {
            panic!("expected title, got {scene:?}");
        };
        assert_eq!(cells[0], None);
        assert_eq!(cells[1], Some(expected[1]));
        let output = framebuffer_rgba_for_scenes(&framebuffer, None, scene);
        assert_eq!(pixel(&output, 12, 17), rgba(LIGHTS_OUT_TITLE_PALETTE[4]));
        assert_eq!(pixel(&output, 0, 0), rgba(LIGHTS_OUT_TITLE_PALETTE[1]));
        let (x, y) = lights_out_cell_origin(LIGHTS_OUT_TITLE_X, LIGHTS_OUT_TITLE_Y, 8, 3);
        assert_eq!(pixel(&output, x + 11, y + 11), [0xFF, 0x8A, 0x96, 0xFF]);

        // A logo letter whose outline frames a tile and whose face fills the
        // sample, but with a hole a real button never has.
        let mut letter = framebuffer.clone();
        for dy in 3..18 {
            for dx in 11..13 {
                letter[(y + dy) * SCREEN_WIDTH + x + dx] = 0;
            }
        }
        let Some(LightsOutScene::Title { cells, .. }) =
            detect_lights_out_scene(&letter, &signatures)
        else {
            panic!("expected title");
        };
        assert_eq!(cells[3], None);

        let mut sparse = synthetic_title_frame().0;
        for cell in 0..48 - (LIGHTS_OUT_TITLE_MIN_CELLS - 1) {
            let (x0, y0) = lights_out_cell_origin(LIGHTS_OUT_TITLE_X, LIGHTS_OUT_TITLE_Y, 8, cell);
            for y in y0..y0 + LIGHTS_OUT_CELL_SIZE {
                for x in x0..x0 + LIGHTS_OUT_CELL_SIZE {
                    sparse[y * SCREEN_WIDTH + x] = LIGHTS_OUT_TITLE_GAP_PEN;
                }
            }
        }
        assert_eq!(detect_lights_out_scene(&sparse, &signatures), None);
    }

    #[test]
    fn lights_out_copyright_requires_the_exact_screen() {
        let mut framebuffer = Box::new([4; FRAMEBUFFER_SIZE]);
        framebuffer[20 * SCREEN_WIDTH + 40] = 0;
        framebuffer[100 * SCREEN_WIDTH + 40] = 0;
        let signatures = LightsOutSignatures {
            copyright_crc: crc32(&framebuffer[..]),
            board_anchor: &LIGHTS_OUT_BOARD_ANCHOR,
            keypad: &LIGHTS_OUT_KEYPAD_SIGNATURE,
        };
        let scene = detect_lights_out_scene(&framebuffer, &signatures);
        assert_eq!(scene, Some(LightsOutScene::Copyright));
        let output = framebuffer_rgba_for_scenes(&framebuffer, None, scene);
        assert_eq!(pixel(&output, 40, 20), [0xD8, 0x00, 0x26, 0xFF]);
        assert_eq!(
            pixel(&output, 40, 100),
            rgba(LIGHTS_OUT_COPYRIGHT_TEXT_PALETTE[0])
        );
        assert_eq!(
            pixel(&output, 0, 0),
            rgba(LIGHTS_OUT_COPYRIGHT_TEXT_PALETTE[4])
        );

        framebuffer[0] = 3;
        assert_eq!(detect_lights_out_scene(&framebuffer, &signatures), None);
    }

    #[test]
    fn lights_out_scene_requires_the_supported_bios() {
        let (framebuffer, _) = synthetic_title_frame();
        assert!(lights_out_color_scene(&framebuffer, known_bios_info()).is_some());
        let unknown_bios = BiosInfo {
            internal_crc: INTERNAL_CRC,
            kernel_crc: KERNEL_CRC ^ 1,
        };
        assert_eq!(lights_out_color_scene(&framebuffer, unknown_bios), None);
    }
}
