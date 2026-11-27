//! Optional display-only colour treatment for positively identified BIOS scenes.
//!
//! Per-game colour lives in the `gc-enhance` crate behind
//! [`crate::enhance::Enhancement::present`].

use crate::bios::{BiosInfo, INTERNAL_CRC, KERNEL_CRC};
use crate::enhance::{SignatureBlock, signature_matches as block_signature_matches};
use crate::system::{PENS, SCREEN_HEIGHT, SCREEN_WIDTH};

const FRAMEBUFFER_SIZE: usize = SCREEN_WIDTH * SCREEN_HEIGHT;
const SIGNATURE_BLOCK_SIZE: usize = 16;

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

/// The frame in the LCD palette, or in BIOS colour when `enabled` and the
/// frame is a recognised BIOS scene.
pub fn framebuffer_rgba_with_bios_color(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
    enabled: bool,
) -> Vec<u8> {
    framebuffer_rgba_with_owner(framebuffer, bios, FrameOwner::Unknown, enabled)
}

/// As [`framebuffer_rgba_with_bios_color`] for a frame whose producer is known.
pub fn framebuffer_rgba_with_owner(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    bios: BiosInfo,
    owner: FrameOwner,
    bios_color_enabled: bool,
) -> Vec<u8> {
    match bios_color_enabled
        .then(|| bios_color_scene_for_owner(framebuffer, bios, owner))
        .flatten()
    {
        Some(scene) => crate::bios_color::bios_scene_rgba(framebuffer, scene),
        None => lcd_rgba(framebuffer),
    }
}

/// The frame in the plain LCD palette.
pub fn lcd_rgba(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> Vec<u8> {
    let mut output = Vec::with_capacity(FRAMEBUFFER_SIZE * 4);
    for &pen in framebuffer.iter() {
        let [r, g, b] = PENS[pen as usize];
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
    block_signature_matches(
        framebuffer,
        signature,
        SIGNATURE_BLOCK_SIZE,
        minimum_matches,
    )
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
}
