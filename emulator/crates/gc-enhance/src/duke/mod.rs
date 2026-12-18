//! Duke Nukem 3D enhancements: touch-screen aiming and the automap. See
//! `docs/duke-nukem-3d-design.md`.

pub mod automap;
pub mod touch_aim;

/// Mode byte (the main loop's handler index).
const MODE: usize = 0xBE;
/// Duke is walking the level.
const GAMEPLAY: u8 = 0x03;
/// Going through a door or round a corridor's end.
const TRANSITION: u8 = 0x84;
/// The pause dialog.
const PAUSE: u8 = 0x07;
