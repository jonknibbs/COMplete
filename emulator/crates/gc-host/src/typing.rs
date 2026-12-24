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

use gc_core::crc32::crc32;
use gc_core::bus::{GRID_COLUMNS, GRID_ROWS, InputState};
use gc_core::System;
use gc_core::presentation::FrameOwner;
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

mod profiles;

pub use profiles::PROFILES;

/// Frames to wait for a keyboard to appear before dropping queued text
/// (long enough for a Wheel of Fortune spin).
pub const STALL_FRAMES: u32 = 600;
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

/// A cartridge's (or the BIOS's) on-screen keyboards.
#[derive(Debug)]
pub struct Profile {
    pub name: &'static str,
    /// CRC-32 and size of the unpatched cartridge file; size 0 marks the
    /// BIOS's own apps.
    pub cart_crc: u32,
    pub cart_size: usize,
    /// Frames the stylus holds a key.
    pub press_frames: u32,
    /// Frames between keys, so the cart sees the release and redraws.
    pub gap_frames: u32,
    /// Frames to wait after a key that changes screen (opening the keyboard,
    /// caps lock, symbols) before looking at the screen again.
    pub settle_frames: u32,
    /// Frames a screen must show unchanged before typing on it, so a
    /// keyboard that has just appeared is ready for input.
    pub stable_frames: u32,
    /// Characters dropped without a notice, e.g. spaces where the cart
    /// skips word gaps by itself.
    pub ignored: &'static str,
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

    /// `ch`, or its other case when only that has a key (carts with
    /// capitals only); `None` when neither can be typed.
    pub fn typeable(&self, ch: char) -> Option<char> {
        if self.can_type(ch) {
            return Some(ch);
        }
        let other = other_case(ch)?;
        self.can_type(other).then_some(other)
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
        .find(|p| p.cart_size != 0 && p.cart_crc == cart_crc && p.cart_size == cart_size)
}

/// The profiles' names for messages, each once (both BIOSes have a Calculator).
pub fn names(profiles: &[&Profile]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for profile in profiles {
        if !names.contains(&profile.name) {
            names.push(profile.name);
        }
    }
    names.join(" / ")
}

/// Profiles for the BIOS's own apps: the console BIOS's Phone Book and
/// Calculator, and the COMplete open BIOS's keyboards.
pub fn bios_profiles() -> impl Iterator<Item = &'static Profile> {
    PROFILES.iter().filter(|p| p.cart_size == 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Ready,
    Press { cell: Cell, left: u32, gap: u32 },
    Gap { left: u32 },
}

/// Types queued text on whichever profile's keyboard is showing.
#[derive(Debug)]
pub struct Typist {
    profiles: Vec<&'static Profile>,
    /// The profile of the keyboard typed on last; its timing applies.
    current: &'static Profile,
    queue: VecDeque<char>,
    phase: Phase,
    waited: u32,
    /// The screen detected on recent frames and for how many in a row.
    seen: Option<(&'static str, &'static str)>,
    steady: u32,
    hops: u32,
    notices: Vec<String>,
}

impl Typist {
    pub fn new(profile: &'static Profile) -> Self {
        Self::with_profiles(vec![profile])
    }

    /// A typist for several profiles (a cart's and the BIOS's), tried in
    /// order. Panics if `profiles` is empty.
    pub fn with_profiles(profiles: Vec<&'static Profile>) -> Self {
        let current = profiles[0];
        Self {
            profiles,
            current,
            queue: VecDeque::new(),
            phase: Phase::Ready,
            waited: 0,
            seen: None,
            steady: 0,
            hops: 0,
            notices: Vec::new(),
        }
    }

    pub fn profiles(&self) -> &[&'static Profile] {
        &self.profiles
    }

    /// The keyboard showing, if any, and its profile.
    fn detect(&self, framebuffer: &[u8]) -> Option<(&'static Profile, &'static Screen)> {
        self.profiles
            .iter()
            .find_map(|&p| Some((p, p.detect(framebuffer)?)))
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
        let detected = if self.queue.is_empty() {
            None
        } else {
            self.detect(framebuffer)
        };
        let name = detected.map(|(p, s)| (p.name, s.name));
        if name == self.seen {
            self.steady = self.steady.saturating_add(1);
        } else {
            self.seen = name;
            self.steady = 1;
        }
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
        let Some(&queued) = self.queue.front() else {
            return;
        };
        if input.stylus.is_some() {
            // The user is touching the screen; wait until they let go.
            return;
        }
        if !self.profiles.iter().any(|p| p.typeable(queued).is_some()) {
            self.queue.pop_front();
            if !self.profiles.iter().any(|p| p.ignored.contains(queued)) {
                self.notices.push(format!(
                    "{} has no key for {}",
                    names(&self.profiles),
                    describe(queued)
                ));
            }
            return;
        }
        let Some((profile, screen)) = detected else {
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
        self.current = profile;
        if self.steady < profile.stable_frames {
            return;
        }
        let Some(ch) = profile.typeable(queued) else {
            self.queue.pop_front();
            if !profile.ignored.contains(queued) {
                self.notices.push(format!(
                    "the {} keyboard has no key for {}",
                    screen.name,
                    describe(queued)
                ));
            }
            return;
        };
        let reachable = |c: char| screen.cell_for(c).is_some() || profile.route(screen, c).is_some();
        // With no way to the exact key from here, the other case will do
        // (a keyboard with capitals only, next to one with both).
        let ch = match other_case(ch) {
            Some(other) if !reachable(ch) && reachable(other) => other,
            _ => ch,
        };
        let route = profile.route(screen, ch);
        if let Some(cell) = screen.cell_for(ch) {
            self.queue.pop_front();
            self.hops = 0;
            self.press(cell, profile.gap_frames, input);
        } else if let Some(cell) = route
            && self.hops < MAX_HOPS
        {
            self.hops += 1;
            self.press(cell, profile.settle_frames, input);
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
            left: self.current.press_frames.max(1),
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

/// The other case of a letter, if it has one.
fn other_case(ch: char) -> Option<char> {
    let other = if ch.is_lowercase() {
        ch.to_uppercase().next()?
    } else {
        ch.to_lowercase().next()?
    };
    (other != ch).then_some(other)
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

/// Lets `typist` press its next on-screen key, judging the keyboard from
/// the last completed frame. Call after setting the user's input.
pub fn step(system: &mut System, typist: &mut Typist) {
    let (framebuffer, input) = system.frame_and_input_mut();
    typist.step(&framebuffer[..], input);
}

/// Keyboard profiles that may be on screen: the inserted carts', then the
/// BIOS apps' until a cartridge has taken over the display.
pub fn profiles_on(system: &System) -> Vec<&'static Profile> {
    let carts = system
        .bus()
        .carts()
        .iter()
        .flatten()
        .filter_map(|cart| profile_for(cart.original_crc, cart.file_size));
    let bios = (system.frame_owner() != FrameOwner::Cartridge)
        .then(bios_profiles)
        .into_iter()
        .flatten();
    carts.chain(bios).collect()
}

#[cfg(test)]
mod tests;
