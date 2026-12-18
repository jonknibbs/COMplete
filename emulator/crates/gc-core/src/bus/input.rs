//! Buttons, the 13x10 touch grid and the key-matrix mux on P0-P2.

use super::GameComBus;
use crate::regs;

/// Buttons, as bit flags. A set bit means "pressed".
pub mod button {
    pub const UP: u16 = 1 << 0;
    pub const DOWN: u16 = 1 << 1;
    pub const LEFT: u16 = 1 << 2;
    pub const RIGHT: u16 = 1 << 3;
    pub const MENU: u16 = 1 << 4;
    pub const PAUSE: u16 = 1 << 5;
    pub const SOUND: u16 = 1 << 6;
    pub const A: u16 = 1 << 7;
    pub const B: u16 = 1 << 8;
    pub const C: u16 = 1 << 9;
    pub const POWER: u16 = 1 << 10;
    pub const D: u16 = 1 << 11;
}

pub const GRID_COLUMNS: usize = 13;
pub const GRID_ROWS: usize = 10;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputState {
    /// [`button`] flags.
    pub buttons: u16,
    /// Touch grid cell `(column 0..13, row 0..10)` being pressed, if any.
    pub stylus: Option<(u8, u8)>,
}

/// What enhancements change in the input the game reads, leaving the
/// player's own [`InputState`] as the frontend set it (see
/// `Enhancement::input_map`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputMap {
    /// [`button`] flags held as well as the player's.
    pub hold: u16,
    /// The game sees no stylus.
    pub hide_stylus: bool,
}

impl InputMap {
    /// Both maps at once.
    pub fn and(self, other: InputMap) -> InputMap {
        InputMap {
            hold: self.hold | other.hold,
            hide_stylus: self.hide_stylus || other.hide_stylus,
        }
    }
}

impl InputState {
    /// Maps a screen pixel (200x160) to the 13x10 touch grid (tentative mapping).
    pub fn set_stylus_pixel(&mut self, x: u32, y: u32) {
        let col = (x.min(199) * GRID_COLUMNS as u32 / 200) as u8;
        let row = (y.min(159) * GRID_ROWS as u32 / 160) as u8;
        self.stylus = Some((col, row));
    }

    /// This input as the game reads it with `map` applied.
    pub fn mapped(self, map: InputMap) -> InputState {
        InputState {
            buttons: self.buttons | map.hold,
            stylus: if map.hide_stylus { None } else { self.stylus },
        }
    }

    fn in0(&self) -> u8 {
        !(self.buttons as u8)
    }

    fn in1(&self) -> u8 {
        !((self.buttons >> 8) as u8 & 0x03)
    }

    fn in2(&self) -> u8 {
        !((self.buttons >> 10) as u8 & 0x03)
    }

    /// Active-high row mask for a grid column (MAME `GRID.n`).
    fn grid(&self, column: usize) -> u16 {
        match self.stylus {
            Some((c, r)) if c as usize == column && (r as usize) < GRID_ROWS => 1 << r,
            _ => 0,
        }
    }
}

impl GameComBus {
    /// The input the game reads: the player's, with the enhancements' map.
    pub(crate) fn game_input(&self) -> InputState {
        self.input.mapped(self.input_map)
    }

    fn handle_stylus(&mut self, input: InputState, column: usize) {
        let data = input.grid(column);
        if data != 0 {
            let y = data ^ 0x3FF;
            self.ram[regs::P0 as usize] = y as u8;
            self.ram[regs::P1 as usize] = (self.ram[regs::P1 as usize] & 0xFC) | (y >> 8) as u8;
        } else {
            self.ram[regs::P0 as usize] = 0xFF;
            self.ram[regs::P1 as usize] |= 3;
        }
    }

    pub(super) fn handle_input_mux(&mut self, mux: u16) {
        self.input_mux = mux;
        let input = self.game_input();
        self.latched_input = input;
        let (p0, p1) = (regs::P0 as usize, regs::P1 as usize);
        match mux {
            0x7FFF => {
                self.ram[p0] = input.in0();
                self.ram[p1] = (self.ram[p1] & 0xFC) | (input.in1() & 3);
            }
            0xFFFF => {
                self.ram[p0] = (self.ram[p0] & 0xFC) | (input.in2() & 3);
                self.ram[p1] = 0xFF;
            }
            _ => {
                const COLUMNS: [u16; GRID_COLUMNS] = [
                    0xFFFB, 0xFFF7, 0xFFEF, 0xFFDF, 0xFFBF, 0xFF7F, 0xFEFF, 0xFDFF, 0xFBFF, 0xF7FF,
                    0xEFFF, 0xDFFF, 0xBFFF,
                ];
                if let Some(col) = COLUMNS.iter().position(|&m| m == mux) {
                    self.handle_stylus(input, col);
                }
            }
        }
    }
}
