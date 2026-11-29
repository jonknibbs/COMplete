//! Typing on a cartridge's on-screen keyboard from text.
//!
//! The Game.com touch screen is a 13x10 grid of cells, so pressing an
//! on-screen key means holding the stylus on that key's cell for a few frames.
//! A [`Profile`] describes one cartridge's keyboards as [`Screen`]s: how to
//! recognise each one on the LCD (small regions with known contents), which
//! cell types which character, and which cell leads to another screen (open
//! the keyboard, switch to symbols, caps lock). A [`Typist`] works through a
//! queue of characters, finding the screen that has the next one, and drives
//! the stylus to type it.
//!
//! Arrow keys are written as the characters `←` `→` `↑` `↓`, Enter as `\n`,
//! Backspace as `\x08` and Tab as `\t`.

use std::collections::VecDeque;

use crate::crc32::crc32;
use crate::memory::{GRID_COLUMNS, GRID_ROWS, InputState};
use crate::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

mod profiles;

pub use profiles::PROFILES;

/// Frames to wait for a keyboard to appear before dropping queued text.
pub const STALL_FRAMES: u32 = 120;
/// Screen changes allowed while looking for one character.
const MAX_HOPS: u32 = 6;
/// Marks a cell that types nothing in [`Screen::rows`].
pub const NO_KEY: char = '\0';

/// A touch-grid cell, `(column 0..13, row 0..10)`.
pub type Cell = (u8, u8);

/// A screen region whose pen indices must have this CRC-32.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub x: u8,
    pub y: u8,
    pub w: u8,
    pub h: u8,
    pub crc: u32,
}

impl Probe {
    pub fn matches(&self, framebuffer: &[u8]) -> bool {
        region_crc(framebuffer, self.x, self.y, self.w, self.h) == Some(self.crc)
    }
}

/// CRC-32 of the pen indices in a rectangle, row-major; `None` if it does not
/// fit on the screen.
pub fn region_crc(framebuffer: &[u8], x: u8, y: u8, w: u8, h: u8) -> Option<u32> {
    let (x, y, w, h) = (x as usize, y as usize, w as usize, h as usize);
    if w == 0 || h == 0 || x + w > SCREEN_WIDTH || y + h > SCREEN_HEIGHT {
        return None;
    }
    let mut pens = Vec::with_capacity(w * h);
    for row in y..y + h {
        let start = row * SCREEN_WIDTH + x;
        pens.extend_from_slice(framebuffer.get(start..start + w)?);
    }
    Some(crc32(&pens))
}

/// One state of a cartridge's keyboard.
#[derive(Debug)]
pub struct Screen {
    pub name: &'static str,
    /// All must match for this screen to be showing. Screens are tried in
    /// profile order, so a screen that is a special case of another (caps
    /// on) comes first.
    pub detect: &'static [Probe],
    /// `(grid row, characters)`: character `n` is typed by column `n`;
    /// [`NO_KEY`] marks a cell that types nothing.
    pub rows: &'static [(u8, &'static str)],
    /// `(screen name, cell)`: tapping the cell leads to that screen.
    pub links: &'static [(&'static str, Cell)],
}

impl Screen {
    /// The cell that types `ch` here (the leftmost, if a key spans cells).
    pub fn cell_for(&self, ch: char) -> Option<Cell> {
        self.rows.iter().find_map(|&(row, keys)| {
            keys.chars()
                .position(|k| k == ch && k != NO_KEY)
                .map(|col| (col as u8, row))
        })
    }

    pub fn showing(&self, framebuffer: &[u8]) -> bool {
        self.detect.iter().all(|p| p.matches(framebuffer))
    }
}

/// A cartridge's on-screen keyboards.
#[derive(Debug)]
pub struct Profile {
    pub name: &'static str,
    /// CRC-32 and size of the unpatched cartridge file.
    pub cart_crc: u32,
    pub cart_size: usize,
    /// Frames the stylus holds a key.
    pub press_frames: u32,
    /// Frames between keys, so the cart sees the release and redraws.
    pub gap_frames: u32,
    /// Frames to wait after a key that changes screen (opening the keyboard,
    /// caps lock, symbols) before looking at the screen again.
    pub settle_frames: u32,
    pub screens: &'static [Screen],
}

impl Profile {
    /// The keyboard screen showing, if any.
    pub fn detect(&self, framebuffer: &[u8]) -> Option<&'static Screen> {
        self.screens.iter().find(|s| s.showing(framebuffer))
    }

    pub fn screen(&self, name: &str) -> Option<&'static Screen> {
        self.screens.iter().find(|s| s.name == name)
    }

    /// Whether any screen can type `ch`.
    pub fn can_type(&self, ch: char) -> bool {
        self.screens.iter().any(|s| s.cell_for(ch).is_some())
    }

    /// The first tap on the shortest way from `from` to a screen that types `ch`.
    fn route(&self, from: &'static Screen, ch: char) -> Option<Cell> {
        let mut seen = vec![from.name];
        let mut frontier: VecDeque<(&'static Screen, Cell)> = from
            .links
            .iter()
            .filter_map(|&(to, cell)| Some((self.screen(to)?, cell)))
            .collect();
        while let Some((screen, first)) = frontier.pop_front() {
            if seen.contains(&screen.name) {
                continue;
            }
            if screen.cell_for(ch).is_some() {
                return Some(first);
            }
            seen.push(screen.name);
            frontier.extend(
                screen
                    .links
                    .iter()
                    .filter_map(|&(to, _)| Some((self.screen(to)?, first))),
            );
        }
        None
    }
}

/// The keyboard profile for a cartridge, by unpatched CRC-32 and size.
pub fn profile_for(cart_crc: u32, cart_size: usize) -> Option<&'static Profile> {
    PROFILES
        .iter()
        .find(|p| p.cart_crc == cart_crc && p.cart_size == cart_size)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Ready,
    Press { cell: Cell, left: u32, gap: u32 },
    Gap { left: u32 },
}

/// Types queued text on a cartridge's on-screen keyboard.
#[derive(Debug)]
pub struct Typist {
    profile: &'static Profile,
    queue: VecDeque<char>,
    phase: Phase,
    waited: u32,
    hops: u32,
    notices: Vec<String>,
}

impl Typist {
    pub fn new(profile: &'static Profile) -> Self {
        Self {
            profile,
            queue: VecDeque::new(),
            phase: Phase::Ready,
            waited: 0,
            hops: 0,
            notices: Vec::new(),
        }
    }

    pub fn profile(&self) -> &'static Profile {
        self.profile
    }

    /// Queues text; `\r` and `\r\n` count as Enter.
    pub fn push_str(&mut self, text: &str) {
        let mut last_cr = false;
        for ch in text.chars() {
            match ch {
                '\r' => self.queue.push_back('\n'),
                '\n' if last_cr => {}
                ch => self.queue.push_back(ch),
            }
            last_cr = ch == '\r';
        }
    }

    pub fn push(&mut self, ch: char) {
        self.queue.push_back(if ch == '\r' { '\n' } else { ch });
    }

    /// Characters still to type.
    pub fn pending(&self) -> usize {
        self.queue.len()
    }

    /// Whether the typist is holding the stylus or waiting out a key.
    pub fn busy(&self) -> bool {
        !self.queue.is_empty() || self.phase != Phase::Ready
    }

    /// Drops queued text (a key being pressed is still released normally).
    pub fn clear(&mut self) {
        self.queue.clear();
        self.hops = 0;
        self.waited = 0;
    }

    /// Messages about text that could not be typed, oldest first.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// Call before each emulated frame, after the user's own input is set:
    /// holds the stylus on the next key when one is due.
    pub fn step(&mut self, framebuffer: &[u8], input: &mut InputState) {
        match self.phase {
            Phase::Press { .. } => return self.hold(input),
            Phase::Gap { left } => {
                self.phase = if left > 1 {
                    Phase::Gap { left: left - 1 }
                } else {
                    Phase::Ready
                };
                return;
            }
            Phase::Ready => {}
        }
        let Some(&ch) = self.queue.front() else {
            return;
        };
        if input.stylus.is_some() {
            // The user is touching the screen; wait until they let go.
            return;
        }
        if !self.profile.can_type(ch) {
            self.queue.pop_front();
            self.notices
                .push(format!("{} has no key for {}", self.profile.name, describe(ch)));
            return;
        }
        let Some(screen) = self.profile.detect(framebuffer) else {
            self.waited += 1;
            if self.waited >= STALL_FRAMES {
                self.notices.push(format!(
                    "no on-screen keyboard showing; dropped {} characters",
                    self.queue.len()
                ));
                self.clear();
            }
            return;
        };
        self.waited = 0;
        if let Some(cell) = screen.cell_for(ch) {
            self.queue.pop_front();
            self.hops = 0;
            self.press(cell, self.profile.gap_frames, input);
        } else if let Some(cell) = self.profile.route(screen, ch)
            && self.hops < MAX_HOPS
        {
            self.hops += 1;
            self.press(cell, self.profile.settle_frames, input);
        } else {
            self.queue.pop_front();
            self.hops = 0;
            self.notices.push(format!(
                "could not reach the key for {} from the {} keyboard",
                describe(ch),
                screen.name
            ));
        }
    }

    fn press(&mut self, cell: Cell, gap: u32, input: &mut InputState) {
        self.phase = Phase::Press {
            cell,
            left: self.profile.press_frames.max(1),
            gap,
        };
        self.hold(input);
    }

    fn hold(&mut self, input: &mut InputState) {
        let Phase::Press { cell, left, gap } = self.phase else {
            return;
        };
        input.stylus = Some(cell);
        self.phase = if left > 1 {
            Phase::Press {
                cell,
                left: left - 1,
                gap,
            }
        } else {
            Phase::Gap { left: gap.max(1) }
        };
    }
}

/// A character for messages: printable ones quoted, the rest named.
pub fn describe(ch: char) -> String {
    match ch {
        '\n' => "Enter".into(),
        '\t' => "Tab".into(),
        '\x08' => "Backspace".into(),
        ' ' => "Space".into(),
        c if c.is_control() => format!("U+{:04X}", c as u32),
        c => format!("'{c}'"),
    }
}

/// Checks a profile's tables: rows and cells on the grid, links to real screens.
pub fn validate(profile: &Profile) -> Result<(), String> {
    for screen in profile.screens {
        let what = format!("{} screen {}", profile.name, screen.name);
        if screen.detect.is_empty() {
            return Err(format!("{what} has no probes"));
        }
        for &(row, keys) in screen.rows {
            if row as usize >= GRID_ROWS || keys.chars().count() > GRID_COLUMNS {
                return Err(format!("{what} row {row} is off the 13x10 grid"));
            }
        }
        for &(to, (col, row)) in screen.links {
            if profile.screen(to).is_none() {
                return Err(format!("{what} links to unknown screen {to}"));
            }
            if col as usize >= GRID_COLUMNS || row as usize >= GRID_ROWS {
                return Err(format!("{what} link to {to} is off the grid"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
