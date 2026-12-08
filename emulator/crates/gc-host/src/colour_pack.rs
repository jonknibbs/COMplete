//! User colour packs: ramps attached to source artwork and drawing routines
//! of one cartridge, applied at presentation through [`gc_core::provenance`]
//! tags. See `docs/colour-pack-plan.md` for the design and file format.

use std::collections::{BTreeMap, HashMap};

use gc_core::bios::KERNEL_SIZE;
use gc_core::cart::Cart;
use gc_core::provenance::{Tag, TagSource};
use gc_core::System;
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

pub const FORMAT_HEADER: &str = "gc-colour-pack 1";
pub const MAX_RAMPS: u8 = 61;
/// Bytes per row of saved regions: the DMA source width of ROM artwork, so
/// sprite sheets read as pictures in the file.
const SAVE_STRIDE: usize = 64;

pub type Rgb = [u8; 3];

/// Five colours, darkest pen 0 to lightest pen 4, like the LCD pens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ramp {
    pub name: String,
    pub colours: [Rgb; 5],
}

impl Ramp {
    /// A ramp from black through `base` to white.
    pub fn from_base(name: &str, base: Rgb) -> Self {
        let mix = |t: f32, to: f32| -> Rgb {
            base.map(|c| (f32::from(c) + (to - f32::from(c)) * t).round() as u8)
        };
        Self {
            name: name.to_owned(),
            colours: [
                mix(0.75, 0.0),
                mix(0.4, 0.0),
                base,
                mix(0.45, 255.0),
                mix(0.85, 255.0),
            ],
        }
    }
}

/// Read-only memory artwork comes from, as written in a pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PackSource {
    /// Offsets are positions in the cartridge file.
    Cart,
    Kernel,
    /// Internal BIOS ROM; writer rules only.
    Internal,
}

impl PackSource {
    fn name(self) -> &'static str {
        match self {
            Self::Cart => "cart",
            Self::Kernel => "kernel",
            Self::Internal => "internal",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "cart" => Some(Self::Cart),
            "kernel" => Some(Self::Kernel),
            "internal" => Some(Self::Internal),
            _ => None,
        }
    }

    fn bit(self) -> u32 {
        match self {
            Self::Cart => 0,
            Self::Kernel => 1 << 30,
            Self::Internal => 2 << 30,
        }
    }

    fn from_bit(key: u32) -> Self {
        match key >> 30 {
            0 => Self::Cart,
            1 => Self::Kernel,
            _ => Self::Internal,
        }
    }
}

/// What a presented pixel was drawn from, with file-relative offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Unknown,
    Pixel {
        source: PackSource,
        offset: usize,
        pixel: u8,
    },
    Writer {
        source: PackSource,
        offset: usize,
    },
    /// Drawn from a cartridge other than the pack's.
    OtherCart,
}

/// Pixels per row of the artwork sheet: one [`SAVE_STRIDE`]-byte row.
pub const SHEET_ROW: usize = SAVE_STRIDE * 4;

/// One sprite frame: a rectangle of source artwork in the sheet layout DMA
/// reads ROM in (64 bytes, 256 pixels, per row). `start` is the top-left
/// pixel, `offset * 4 + pixel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Cel {
    pub source: PackSource,
    pub start: usize,
    /// Pixels along a sheet row; the cel never wraps to the next row.
    pub width: u16,
    /// Sheet rows.
    pub height: u16,
}

impl Cel {
    pub fn area(&self) -> usize {
        usize::from(self.width) * usize::from(self.height)
    }

    /// Source pixel at column `x`, row `y` of the cel, as (byte, pixel).
    pub fn pixel_at(&self, x: usize, y: usize) -> (usize, u8) {
        let p = self.start + y * SHEET_ROW + x;
        (p / 4, (p % 4) as u8)
    }

    /// Every source pixel of the cel, row by row, as (byte, pixel).
    pub fn pixels(&self) -> impl Iterator<Item = (usize, u8)> + '_ {
        (0..usize::from(self.height))
            .flat_map(move |y| (0..usize::from(self.width)).map(move |x| self.pixel_at(x, y)))
    }

    pub fn contains(&self, source: PackSource, offset: usize, pixel: u8) -> bool {
        let p = offset * 4 + usize::from(pixel);
        if source != self.source || p < self.start {
            return false;
        }
        let row = p / SHEET_ROW - self.start / SHEET_ROW;
        let column = (p % SHEET_ROW).wrapping_sub(self.start % SHEET_ROW);
        row < usize::from(self.height) && column < usize::from(self.width)
    }

    /// Every pixel of `other` is in this cel (e.g. `other` is a clipped draw).
    pub fn contains_cel(&self, other: &Cel) -> bool {
        let (last_offset, last_pixel) = other.pixel_at(
            usize::from(other.width) - 1,
            usize::from(other.height) - 1,
        );
        self.contains(other.source, other.start / 4, (other.start % 4) as u8)
            && self.contains(other.source, last_offset, last_pixel)
    }

    /// Non-empty, inside `size` source bytes and within one sheet row.
    pub fn fits(&self, size: usize) -> bool {
        self.width > 0
            && self.height > 0
            && self.start % SHEET_ROW + usize::from(self.width) <= SHEET_ROW
            && self
                .pixel_at(usize::from(self.width) - 1, usize::from(self.height) - 1)
                .0
                < size
    }
}

/// Sprite frames that show one object (e.g. a character's animation), and
/// optionally a ramp per source value 0-3 that colours all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub shades: [Option<u8>; 4],
    pub cels: Vec<Cel>,
}

/// Source value 0-3 of a pixel in `bytes`, MSB first.
pub fn source_value(bytes: &[u8], offset: usize, pixel: u8) -> Option<u8> {
    bytes.get(offset).map(|byte| (byte >> (6 - 2 * pixel)) & 3)
}

/// Share of a frame's pixels by colouring state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Coverage {
    pub coloured: usize,
    /// Known origin, but no ramp assigned yet.
    pub uncoloured: usize,
    pub unknown: usize,
}

/// Painted source pixels, one byte per pixel (`offset * 4 + pixel`) holding
/// a ramp index or 0, per [`PackSource`]. Dense so presentation costs one
/// array read per screen pixel rather than a hash lookup into a table too
/// big for the cache; a plane is allocated on its source's first paint.
#[derive(Debug, Clone)]
struct Paint {
    planes: [Vec<u8>; 3],
    /// Painted pixels per ramp index.
    counts: [usize; MAX_RAMPS as usize + 1],
}

impl Default for Paint {
    fn default() -> Self {
        Self {
            planes: Default::default(),
            counts: [0; MAX_RAMPS as usize + 1],
        }
    }
}

impl Paint {
    fn plane(source: PackSource) -> usize {
        match source {
            PackSource::Cart => 0,
            PackSource::Kernel => 1,
            PackSource::Internal => 2,
        }
    }

    fn source(plane: usize) -> PackSource {
        [PackSource::Cart, PackSource::Kernel, PackSource::Internal][plane]
    }

    #[inline]
    fn get(&self, source: PackSource, pixel: usize) -> Option<u8> {
        self.planes[Self::plane(source)]
            .get(pixel)
            .copied()
            .filter(|&r| r != 0)
    }

    /// Paints or erases source pixel `pixel`; a new plane is sized for
    /// `size` source bytes so it rarely grows again.
    fn set(&mut self, source: PackSource, pixel: usize, ramp: Option<u8>, size: usize) {
        let plane = &mut self.planes[Self::plane(source)];
        let new = ramp.unwrap_or(0);
        if pixel >= plane.len() {
            if new == 0 {
                return;
            }
            plane.resize((pixel + 1).max(size * 4), 0);
        }
        let old = std::mem::replace(&mut plane[pixel], new);
        if old != 0 {
            self.counts[usize::from(old)] -= 1;
        }
        if new != 0 {
            self.counts[usize::from(new)] += 1;
        }
    }

    fn len(&self) -> usize {
        self.counts.iter().sum()
    }

    fn erase(&mut self, ramp: u8) {
        if self.counts[usize::from(ramp)] == 0 {
            return;
        }
        for plane in &mut self.planes {
            for r in plane.iter_mut().filter(|r| **r == ramp) {
                *r = 0;
            }
        }
        self.counts[usize::from(ramp)] = 0;
    }

    /// Every painted pixel as (source, `offset * 4 + pixel`, ramp), in order.
    fn iter(&self) -> impl Iterator<Item = (PackSource, usize, u8)> + '_ {
        self.planes.iter().enumerate().flat_map(|(i, plane)| {
            plane
                .iter()
                .enumerate()
                .filter(|&(_, &r)| r != 0)
                .map(move |(p, &r)| (Self::source(i), p, r))
        })
    }

    /// Ramp indices in use, each once.
    fn used(&self) -> impl Iterator<Item = u8> + '_ {
        (1..=MAX_RAMPS).filter(|&r| self.counts[usize::from(r)] != 0)
    }
}

impl PartialEq for Paint {
    /// Planes compare by content: unpainted tails of any length are equal.
    fn eq(&self, other: &Self) -> bool {
        self.counts == other.counts
            && self.planes.iter().zip(&other.planes).all(|(a, b)| {
                let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
                long[..short.len()] == short[..] && long[short.len()..].iter().all(|&r| r == 0)
            })
    }
}

/// Largest pack file read; the biggest real packs are about 11 MB.
pub const MAX_PACK_FILE: u64 = 64 << 20;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColourPack {
    pub name: String,
    /// CRC-32 of the unpatched cartridge file.
    pub cart_crc: u32,
    pub cart_size: usize,
    ramps: BTreeMap<u8, Ramp>,
    pixels: Paint,
    /// Writer key (source bit | byte) to ramp.
    writers: HashMap<u32, u8>,
    groups: Vec<Group>,
}

fn writer_key(source: PackSource, offset: usize) -> u32 {
    source.bit() | offset as u32
}

pub fn ramp_char(index: u8) -> char {
    match index {
        1..=9 => (b'0' + index) as char,
        10..=35 => (b'A' + index - 10) as char,
        36..=61 => (b'a' + index - 36) as char,
        _ => '?',
    }
}

fn ramp_index(c: char) -> Option<u8> {
    match c {
        '1'..='9' => Some(c as u8 - b'0'),
        'A'..='Z' => Some(c as u8 - b'A' + 10),
        'a'..='z' => Some(c as u8 - b'a' + 36),
        _ => None,
    }
}

impl ColourPack {
    /// An empty pack for `cart`.
    pub fn for_cart(cart: &Cart) -> Self {
        Self {
            name: cart.title().trim().to_owned(),
            cart_crc: cart.original_crc,
            cart_size: cart.file_size,
            ..Self::default()
        }
    }

    /// An empty pack for the same cartridge, for resolving tags cheaply.
    pub fn probe(&self) -> Self {
        Self {
            cart_crc: self.cart_crc,
            cart_size: self.cart_size,
            ..Self::default()
        }
    }

    pub fn matches_cart(&self, cart: &Cart) -> bool {
        cart.original_crc == self.cart_crc && cart.file_size == self.cart_size
    }

    pub fn is_empty(&self) -> bool {
        self.ramps.is_empty()
            && self.pixels.len() == 0
            && self.writers.is_empty()
            && self.groups.is_empty()
    }

    pub fn ramps(&self) -> impl Iterator<Item = (u8, &Ramp)> {
        self.ramps.iter().map(|(&i, r)| (i, r))
    }

    pub fn ramp(&self, index: u8) -> Option<&Ramp> {
        self.ramps.get(&index)
    }

    /// Adds or replaces ramp `index` (1-61).
    pub fn set_ramp(&mut self, index: u8, ramp: Ramp) -> Result<(), String> {
        if !(1..=MAX_RAMPS).contains(&index) {
            return Err(format!("ramp index must be 1-{MAX_RAMPS}"));
        }
        self.ramps.insert(index, ramp);
        Ok(())
    }

    /// The lowest unused ramp index.
    pub fn free_ramp(&self) -> Option<u8> {
        (1..=MAX_RAMPS).find(|i| !self.ramps.contains_key(i))
    }

    /// Removes a ramp and everything painted with it.
    pub fn remove_ramp(&mut self, index: u8) {
        self.ramps.remove(&index);
        self.pixels.erase(index);
        self.writers.retain(|_, r| *r != index);
        for group in &mut self.groups {
            for shade in &mut group.shades {
                if *shade == Some(index) {
                    *shade = None;
                }
            }
        }
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Sprite groups; groups without cels are not saved.
    pub fn groups_mut(&mut self) -> &mut Vec<Group> {
        &mut self.groups
    }

    /// Index of the group holding `cel`, if any.
    pub fn group_of(&self, cel: &Cel) -> Option<usize> {
        self.groups.iter().position(|g| g.cels.contains(cel))
    }

    /// Paints (`Some`) or erases (`None`) the pixels of `cel` whose source
    /// value in `bytes` passes `allow`. Returns whether anything changed.
    pub fn paint_cel(
        &mut self,
        cel: &Cel,
        bytes: &[u8],
        ramp: Option<u8>,
        allow: impl Fn(u8) -> bool,
    ) -> bool {
        let mut changed = false;
        for (offset, pixel) in cel.pixels() {
            if source_value(bytes, offset, pixel).is_some_and(&allow) {
                changed |= self.pixel_ramp(cel.source, offset, pixel) != ramp;
                self.set_pixel(cel.source, offset, pixel, ramp);
            }
        }
        changed
    }

    /// Colours `cel` by source value: a value with a ramp in `shades` gets
    /// it; a value whose ramp in `old` is now none loses that ramp. Pixels
    /// painted by hand with other ramps are kept. Returns whether anything
    /// changed.
    pub fn apply_shades(
        &mut self,
        cel: &Cel,
        bytes: &[u8],
        old: [Option<u8>; 4],
        shades: [Option<u8>; 4],
    ) -> bool {
        let mut changed = false;
        for (offset, pixel) in cel.pixels() {
            let Some(value) = source_value(bytes, offset, pixel) else {
                continue;
            };
            let current = self.pixel_ramp(cel.source, offset, pixel);
            let new = match (shades[usize::from(value)], old[usize::from(value)]) {
                (Some(ramp), _) => Some(ramp),
                (None, Some(was)) if current == Some(was) => None,
                _ => current,
            };
            if new != current {
                self.set_pixel(cel.source, offset, pixel, new);
                changed = true;
            }
        }
        changed
    }

    /// Pixels and writer rules painted with each ramp.
    pub fn ramp_usage(&self, index: u8) -> (usize, usize) {
        (
            self.pixels.counts.get(usize::from(index)).copied().unwrap_or(0),
            self.writers.values().filter(|&&r| r == index).count(),
        )
    }

    pub fn pixel_ramp(&self, source: PackSource, offset: usize, pixel: u8) -> Option<u8> {
        self.pixels.get(source, offset * 4 + usize::from(pixel & 3))
    }

    /// Paints (`Some`) or erases (`None`) one source pixel.
    pub fn set_pixel(&mut self, source: PackSource, offset: usize, pixel: u8, ramp: Option<u8>) {
        let size = self.source_size(source);
        self.pixels
            .set(source, offset * 4 + usize::from(pixel & 3), ramp, size);
    }

    pub fn painted_pixels(&self) -> usize {
        self.pixels.len()
    }

    pub fn writer_ramp(&self, source: PackSource, offset: usize) -> Option<u8> {
        self.writers.get(&writer_key(source, offset)).copied()
    }

    pub fn set_writer(&mut self, source: PackSource, offset: usize, ramp: Option<u8>) {
        let key = writer_key(source, offset);
        match ramp {
            Some(r) => self.writers.insert(key, r),
            None => self.writers.remove(&key),
        };
    }

    /// Writer rules sorted by source and offset.
    pub fn writers(&self) -> Vec<(PackSource, usize, u8)> {
        let mut rules: Vec<_> = self
            .writers
            .iter()
            .map(|(&k, &r)| (PackSource::from_bit(k), (k & 0x3FFF_FFFF) as usize, r))
            .collect();
        rules.sort();
        rules
    }

    /// Pack source and file offset of ROM byte `index`, if it belongs to
    /// this pack's cartridge or the kernel.
    pub fn locate(
        &self,
        source: TagSource,
        index: usize,
        carts: &[Option<Cart>; 2],
    ) -> Option<(PackSource, usize)> {
        match source {
            TagSource::Cart(slot) => {
                let cart = carts.get(slot)?.as_ref()?;
                if !self.matches_cart(cart) {
                    return None;
                }
                Some((PackSource::Cart, cart.file_offset(index)?))
            }
            TagSource::Kernel => Some((PackSource::Kernel, index)),
            TagSource::Internal => None,
        }
    }

    /// Resolves a provenance tag against the inserted cartridges.
    pub fn origin(&self, tag: u32, carts: &[Option<Cart>; 2]) -> Origin {
        let cart_offset = |slot: usize, rom_index: usize| -> Option<usize> {
            let cart = carts.get(slot)?.as_ref()?;
            if !self.matches_cart(cart) {
                return None;
            }
            cart.file_offset(rom_index)
        };
        match Tag::decode(tag) {
            Tag::Unknown => Origin::Unknown,
            Tag::Pixel {
                source,
                offset,
                pixel,
            } => match source {
                TagSource::Cart(slot) => match cart_offset(slot, offset) {
                    Some(offset) => Origin::Pixel {
                        source: PackSource::Cart,
                        offset,
                        pixel,
                    },
                    None => Origin::OtherCart,
                },
                TagSource::Kernel => Origin::Pixel {
                    source: PackSource::Kernel,
                    offset,
                    pixel,
                },
                TagSource::Internal => Origin::Unknown,
            },
            Tag::Writer { source, offset } => match source {
                TagSource::Cart(slot) => match cart_offset(slot, offset) {
                    Some(offset) => Origin::Writer {
                        source: PackSource::Cart,
                        offset,
                    },
                    None => Origin::OtherCart,
                },
                TagSource::Kernel => Origin::Writer {
                    source: PackSource::Kernel,
                    offset,
                },
                TagSource::Internal => Origin::Writer {
                    source: PackSource::Internal,
                    offset,
                },
            },
        }
    }

    fn origin_ramp(&self, origin: Origin) -> Option<u8> {
        match origin {
            Origin::Pixel {
                source,
                offset,
                pixel,
            } => self.pixel_ramp(source, offset, pixel),
            Origin::Writer { source, offset } => self.writer_ramp(source, offset),
            Origin::Unknown | Origin::OtherCart => None,
        }
    }

    /// Paints (`Some`) or erases (`None`) whatever a screen pixel with `tag`
    /// was drawn from: its source pixel, or with `writers` its drawing
    /// routine (which colours everything that routine draws). Returns whether
    /// anything changed.
    pub fn paint_tag(
        &mut self,
        tag: u32,
        carts: &[Option<Cart>; 2],
        ramp: Option<u8>,
        writers: bool,
    ) -> bool {
        match self.origin(tag, carts) {
            Origin::Pixel {
                source,
                offset,
                pixel,
            } => {
                let changed = self.pixel_ramp(source, offset, pixel) != ramp;
                self.set_pixel(source, offset, pixel, ramp);
                changed
            }
            Origin::Writer { source, offset } if writers => {
                let changed = self.writer_ramp(source, offset) != ramp;
                self.set_writer(source, offset, ramp);
                changed
            }
            _ => false,
        }
    }

    /// Ramp index for a tag, if painted.
    pub fn tag_ramp(&self, tag: u32, carts: &[Option<Cart>; 2]) -> Option<u8> {
        self.origin_ramp(self.origin(tag, carts))
    }

    /// Recolours `rgba` pixels whose tag has a ramp; others are untouched.
    pub fn apply(&self, rgba: &mut [u8], pens: &[u8], tags: &[u32], carts: &[Option<Cart>; 2]) {
        let colours = self.ramp_table();
        let mut last_tag = u32::MAX;
        let mut last_ramp: Option<&[Rgb; 5]> = None;
        for ((&tag, &pen), out) in tags.iter().zip(pens).zip(rgba.as_chunks_mut::<4>().0) {
            if tag == gc_core::provenance::TAG_UNKNOWN {
                continue;
            }
            if tag != last_tag {
                last_tag = tag;
                last_ramp = self
                    .tag_ramp(tag, carts)
                    .and_then(|r| colours[usize::from(r)]);
            }
            if let Some(ramp) = last_ramp {
                out[..3].copy_from_slice(&ramp[usize::from(pen.min(4))]);
            }
        }
    }

    /// Colours of each defined ramp, by index, for per-pixel lookups.
    fn ramp_table(&self) -> [Option<&[Rgb; 5]>; MAX_RAMPS as usize + 1] {
        let mut table = [None; MAX_RAMPS as usize + 1];
        for (&index, ramp) in &self.ramps {
            table[usize::from(index)] = Some(&ramp.colours);
        }
        table
    }

    pub fn coverage(&self, tags: &[u32], carts: &[Option<Cart>; 2]) -> Coverage {
        let colours = self.ramp_table();
        let mut coverage = Coverage::default();
        for &tag in tags {
            match self.origin(tag, carts) {
                Origin::Unknown | Origin::OtherCart => coverage.unknown += 1,
                origin
                    if self
                        .origin_ramp(origin)
                        .is_some_and(|r| colours[usize::from(r)].is_some()) =>
                {
                    coverage.coloured += 1
                }
                _ => coverage.uncoloured += 1,
            }
        }
        coverage
    }

    /// Reads and parses a pack file, refusing one over [`MAX_PACK_FILE`].
    pub fn read_file(path: &std::path::Path) -> Result<Self, gc_core::file::ReadError> {
        let text = gc_core::file::read_text_capped(path, MAX_PACK_FILE)?;
        Self::parse(&text).map_err(|e| {
            gc_core::file::ReadError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        })
    }

    /// Parses the text format; errors name the offending line.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines().enumerate().map(|(i, l)| (i + 1, l.trim_end()));
        let mut pack = Self::default();
        let mut seen_header = false;
        let mut seen_cart = false;
        while let Some((line_no, line)) = lines.next() {
            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let err = |msg: &str| format!("line {line_no}: {msg}");
            if !seen_header {
                if line != FORMAT_HEADER {
                    return Err(err(&format!("expected '{FORMAT_HEADER}'")));
                }
                seen_header = true;
                continue;
            }
            let (keyword, rest) = line.split_once(' ').unwrap_or((line, ""));
            let words: Vec<&str> = rest.split_whitespace().collect();
            match keyword {
                "cart" => {
                    let [crc, size] = words[..] else {
                        return Err(err("expected 'cart <crc> <size>'"));
                    };
                    pack.cart_crc =
                        u32::from_str_radix(crc, 16).map_err(|_| err("bad cartridge CRC"))?;
                    pack.cart_size = usize::from_str_radix(size, 16)
                        .ok()
                        .filter(|size| gc_core::cart::VALID_SIZES.contains(size))
                        .ok_or_else(|| err("bad cartridge size"))?;
                    seen_cart = true;
                }
                "name" => pack.name = rest.trim().to_owned(),
                "ramp" => {
                    let [index, name, colours @ ..] = &words[..] else {
                        return Err(err("expected 'ramp <index> <name> <5 colours>'"));
                    };
                    let index = single_char(index)
                        .and_then(ramp_index)
                        .ok_or_else(|| err("ramp index must be one of 1-9, A-Z, a-z"))?;
                    if colours.len() != 5 {
                        return Err(err("a ramp needs exactly 5 colours"));
                    }
                    let mut ramp = Ramp {
                        name: (*name).to_owned(),
                        colours: [[0; 3]; 5],
                    };
                    for (slot, text) in ramp.colours.iter_mut().zip(colours) {
                        *slot = parse_rgb(text).ok_or_else(|| err("colours are 'r,g,b' 0-255"))?;
                    }
                    pack.ramps.insert(index, ramp);
                }
                "region" => {
                    let [source, start, stride, width, height] = words[..] else {
                        return Err(err(
                            "expected 'region <source> <offset[.pixel]> <stride> <width> <height>'",
                        ));
                    };
                    let source = PackSource::parse(source)
                        .filter(|&s| s != PackSource::Internal)
                        .ok_or_else(|| err("region source must be cart or kernel"))?;
                    let (offset, first) = match start.split_once('.') {
                        Some((o, p)) => (o, p.parse::<usize>().ok().filter(|&p| p < 4)),
                        None => (start, Some(0)),
                    };
                    let offset =
                        usize::from_str_radix(offset, 16).map_err(|_| err("bad offset"))?;
                    let first = first.ok_or_else(|| err("pixel after '.' must be 0-3"))?;
                    let number = |text: &str| text.parse::<usize>().map_err(|_| err("bad number"));
                    let (stride, width, height) =
                        (number(stride)?, number(width)?, number(height)?);
                    let limit = pack.source_size(source);
                    if offset >= limit {
                        return Err(err(&format!("offset outside the {}", source.name())));
                    }
                    let start_pixel = offset * 4 + first;
                    for y in 0..height {
                        let (row_no, row) = lines
                            .next()
                            .ok_or_else(|| err(&format!("region needs {height} rows")))?;
                        let row = row.trim();
                        if row.chars().count() > width {
                            return Err(format!("line {row_no}: row is wider than {width}"));
                        }
                        for (x, c) in row.chars().enumerate() {
                            if c == '.' {
                                continue;
                            }
                            let ramp = ramp_index(c).ok_or_else(|| {
                                format!("line {row_no}: '{c}' is not '.' or a ramp index")
                            })?;
                            let p = y
                                .checked_mul(stride)
                                .and_then(|row| row.checked_mul(4))
                                .and_then(|row| row.checked_add(start_pixel + x))
                                .unwrap_or(usize::MAX);
                            if p / 4 >= limit {
                                return Err(format!(
                                    "line {row_no}: pixel outside the {}",
                                    source.name()
                                ));
                            }
                            // Later regions win where they overlap.
                            let size = pack.source_size(source);
                            pack.pixels.set(source, p, Some(ramp), size);
                        }
                    }
                }
                "group" => {
                    let [name, shades] = words[..] else {
                        return Err(err("expected 'group <name> <4 shades>'"));
                    };
                    if shades.chars().count() != 4 {
                        return Err(err("group shades are 4 characters, '.' or a ramp index"));
                    }
                    let mut group = Group {
                        name: name.to_owned(),
                        ..Group::default()
                    };
                    for (slot, c) in group.shades.iter_mut().zip(shades.chars()) {
                        if c != '.' {
                            *slot = Some(ramp_index(c).ok_or_else(|| {
                                err(&format!("'{c}' is not '.' or a ramp index"))
                            })?);
                        }
                    }
                    pack.groups.push(group);
                }
                "cel" => {
                    let [source, start, width, height] = words[..] else {
                        return Err(err(
                            "expected 'cel <source> <offset[.pixel]> <width> <height>'",
                        ));
                    };
                    let source = PackSource::parse(source)
                        .filter(|&s| s != PackSource::Internal)
                        .ok_or_else(|| err("cel source must be cart or kernel"))?;
                    let (offset, first) = match start.split_once('.') {
                        Some((o, p)) => (o, p.parse::<usize>().ok().filter(|&p| p < 4)),
                        None => (start, Some(0)),
                    };
                    let offset =
                        usize::from_str_radix(offset, 16).map_err(|_| err("bad offset"))?;
                    let first = first.ok_or_else(|| err("pixel after '.' must be 0-3"))?;
                    if offset >= pack.source_size(source) {
                        return Err(err(&format!("offset outside the {}", source.name())));
                    }
                    let number = |text: &str| text.parse::<u16>().map_err(|_| err("bad number"));
                    let cel = Cel {
                        source,
                        start: offset * 4 + first,
                        width: number(width)?,
                        height: number(height)?,
                    };
                    if !cel.fits(pack.source_size(source)) {
                        return Err(err(
                            "cel must be non-empty, inside the source and within one sheet row",
                        ));
                    }
                    pack.groups
                        .last_mut()
                        .ok_or_else(|| err("'cel' must follow a 'group' line"))?
                        .cels
                        .push(cel);
                }
                "writer" => {
                    let [source, offset, ramp] = words[..] else {
                        return Err(err("expected 'writer <source> <offset> <ramp>'"));
                    };
                    let source = PackSource::parse(source)
                        .ok_or_else(|| err("writer source must be cart, kernel or internal"))?;
                    let offset = usize::from_str_radix(offset, 16)
                        .ok()
                        .filter(|&offset| offset < pack.source_size(source))
                        .ok_or_else(|| err("bad offset"))?;
                    let ramp = single_char(ramp)
                        .and_then(ramp_index)
                        .ok_or_else(|| err("bad ramp index"))?;
                    pack.writers.insert(writer_key(source, offset), ramp);
                }
                _ => return Err(err(&format!("unknown keyword '{keyword}'"))),
            }
        }
        if !seen_header {
            return Err(format!("missing '{FORMAT_HEADER}' header"));
        }
        if !seen_cart {
            return Err("missing 'cart <crc> <size>' line".to_owned());
        }
        if let Some(r) = pack
            .pixels
            .used()
            .chain(pack.writers.values().copied())
            .chain(pack.groups.iter().flat_map(|g| g.shades.iter().flatten().copied()))
            .find(|r| !pack.ramps.contains_key(r))
        {
            return Err(format!("ramp '{}' is used but not defined", ramp_char(r)));
        }
        Ok(pack)
    }

    /// Bytes in `source` for this pack's cartridge.
    pub fn source_size(&self, source: PackSource) -> usize {
        match source {
            PackSource::Cart => self.cart_size,
            PackSource::Kernel => KERNEL_SIZE,
            PackSource::Internal => gc_core::bios::INTERNAL_SIZE,
        }
    }

    /// Serialises to the text format, deterministically.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(FORMAT_HEADER);
        out.push('\n');
        out.push_str(&format!(
            "cart {:08X} {:X}\n",
            self.cart_crc, self.cart_size
        ));
        if !self.name.is_empty() {
            out.push_str(&format!("name {}\n", self.name));
        }
        for (&index, ramp) in &self.ramps {
            let name = word(&ramp.name, "ramp");
            out.push_str(&format!("ramp {} {}", ramp_char(index), name));
            for [r, g, b] in ramp.colours {
                out.push_str(&format!(" {r},{g},{b}"));
            }
            out.push('\n');
        }
        // Group painted pixels into runs of consecutive SAVE_STRIDE-byte rows.
        let mut rows: BTreeMap<(PackSource, usize), BTreeMap<usize, u8>> = BTreeMap::new();
        for (source, pixel, ramp) in self.pixels.iter() {
            let row = pixel / (SAVE_STRIDE * 4);
            rows.entry((source, row))
                .or_default()
                .insert(pixel % (SAVE_STRIDE * 4), ramp);
        }
        let mut runs: Vec<(PackSource, usize, usize)> = Vec::new();
        for &(source, row) in rows.keys() {
            match runs.last_mut() {
                Some((s, start, len)) if *s == source && *start + *len == row => *len += 1,
                _ => runs.push((source, row, 1)),
            }
        }
        for (source, start, len) in runs {
            let columns = (start..start + len).flat_map(|r| rows[&(source, r)].keys().copied());
            let (min, max) = columns.fold((usize::MAX, 0), |(lo, hi), c| (lo.min(c), hi.max(c)));
            let first = start * SAVE_STRIDE * 4 + min;
            let pixel = if first.is_multiple_of(4) {
                String::new()
            } else {
                format!(".{}", first % 4)
            };
            out.push_str(&format!(
                "region {} {:06X}{pixel} {SAVE_STRIDE} {} {len}\n",
                source.name(),
                first / 4,
                max - min + 1
            ));
            for row in start..start + len {
                let painted = &rows[&(source, row)];
                let line: String = (min..=max)
                    .map(|c| painted.get(&c).map_or('.', |&r| ramp_char(r)))
                    .collect();
                out.push_str(line.trim_end_matches('.'));
                out.push('\n');
            }
        }
        for (source, offset, ramp) in self.writers() {
            out.push_str(&format!(
                "writer {} {offset:06X} {}\n",
                source.name(),
                ramp_char(ramp)
            ));
        }
        for group in self.groups.iter().filter(|g| !g.cels.is_empty()) {
            let shades: String = group
                .shades
                .iter()
                .map(|s| s.map_or('.', ramp_char))
                .collect();
            out.push_str(&format!(
                "group {} {shades}\n",
                word(&group.name, "sprite")
            ));
            for cel in &group.cels {
                let pixel = if cel.start.is_multiple_of(4) {
                    String::new()
                } else {
                    format!(".{}", cel.start % 4)
                };
                out.push_str(&format!(
                    "cel {} {:06X}{pixel} {} {}\n",
                    cel.source.name(),
                    cel.start / 4,
                    cel.width,
                    cel.height
                ));
            }
        }
        out
    }
}

/// `name` as one whitespace-free word, or `fallback` if it is empty.
fn word(name: &str, fallback: &str) -> String {
    let joined = name.split_whitespace().collect::<Vec<_>>().join("-");
    if joined.is_empty() {
        fallback.to_owned()
    } else {
        joined
    }
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

fn parse_rgb(text: &str) -> Option<Rgb> {
    let mut parts = text.split(',');
    let mut rgb = [0u8; 3];
    for c in &mut rgb {
        *c = parts.next()?.trim().parse().ok()?;
    }
    parts.next().is_none().then_some(rgb)
}

/// False-colour image of tags (unknown grey), for debugging provenance.
pub fn tags_rgba(tags: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(SCREEN_WIDTH * SCREEN_HEIGHT * 4);
    for &tag in tags {
        let rgb = match Tag::decode(tag) {
            Tag::Unknown => [0x40, 0x40, 0x40],
            // 1 KiB blocks: 16 rows of DMA artwork, so a sprite reads as one hue.
            Tag::Pixel { source, offset, .. } => {
                hue(hash((offset as u32 >> 10) ^ source_salt(source)))
            }
            Tag::Writer { source, offset } => {
                // Writers are pale, to tell CPU drawing from DMA artwork.
                let [r, g, b] = hue(hash(offset as u32 ^ source_salt(source)));
                [r / 3 + 0xA0, g / 3 + 0xA0, b / 3 + 0xA0]
            }
        };
        out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 0xFF]);
    }
    out
}

fn source_salt(source: TagSource) -> u32 {
    match source {
        TagSource::Cart(slot) => slot as u32 * 0x9E37,
        TagSource::Kernel => 0x5555,
        TagSource::Internal => 0xAAAA,
    }
}

fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

fn hue(h: u32) -> Rgb {
    let sector = (h % 6) as u8;
    let t = ((h >> 8) & 0xFF) as u8;
    match sector {
        0 => [255, t, 40],
        1 => [255 - t, 255, 40],
        2 => [40, 255, t],
        3 => [40, 255 - t, 255],
        4 => [t, 40, 255],
        _ => [255, 40, 255 - t],
    }
}

impl gc_core::presentation::Colouriser for ColourPack {
    fn colour(&self, rgba: &mut [u8], framebuffer: &[u8], tags: &[u32], carts: &[Option<Cart>; 2]) {
        self.apply(rgba, framebuffer, tags, carts);
    }
}

/// Installs `pack` on `system` (and starts colour tracking), or removes the
/// installed one.
pub fn install(system: &mut System, pack: Option<ColourPack>) {
    system.set_colouriser(pack.map(|pack| Box::new(pack) as Box<dyn gc_core::presentation::Colouriser>));
}

/// The pack installed on `system`, if its colouriser is one.
pub fn installed(system: &System) -> Option<&ColourPack> {
    let colouriser: &dyn std::any::Any = system.colouriser()?;
    colouriser.downcast_ref()
}

/// How much of the presented frame the installed pack (or an empty one)
/// colours, while tracking.
pub fn coverage(system: &System) -> Option<Coverage> {
    let tags = system.screen_tags()?;
    let carts = system.bus().carts();
    Some(match installed(system) {
        Some(pack) => pack.coverage(tags, carts),
        None => probe(system).coverage(tags, carts),
    })
}

/// The installed pack, or an empty one for the first inserted cartridge, for
/// resolving tags to file offsets.
pub fn probe(system: &System) -> ColourPack {
    match installed(system) {
        Some(pack) => pack.clone(),
        None => first_cart_pack(system),
    }
}

/// An empty pack for the installed pack's cartridge (else the first inserted
/// one): resolves tags with [`ColourPack::origin`] without copying a large
/// pack's colours, as [`probe`] does.
pub fn origin_probe(system: &System) -> ColourPack {
    match installed(system) {
        Some(pack) => pack.probe(),
        None => first_cart_pack(system),
    }
}

fn first_cart_pack(system: &System) -> ColourPack {
    system
        .bus()
        .carts()
        .iter()
        .flatten()
        .next()
        .map(ColourPack::for_cart)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ColourPack {
        let mut pack = ColourPack {
            name: "Test Game".into(),
            cart_crc: 0x1234_ABCD,
            cart_size: 0x4_0000,
            ..Default::default()
        };
        pack.set_ramp(1, Ramp::from_base("sonic-blue", [40, 80, 200]))
            .unwrap();
        pack.set_ramp(36, Ramp::from_base("gold", [220, 170, 40]))
            .unwrap();
        for px in 0..4 {
            pack.set_pixel(PackSource::Cart, 0x1C340, px, Some(1));
        }
        pack.set_pixel(PackSource::Cart, 0x1C340 + 64, 1, Some(36));
        pack.set_pixel(PackSource::Cart, 0x3000, 2, Some(1));
        pack.set_pixel(PackSource::Kernel, 0x100, 0, Some(36));
        pack.set_writer(PackSource::Cart, 0x4321, Some(36));
        pack
    }

    #[test]
    fn text_round_trips() {
        let pack = sample();
        let text = pack.to_text();
        let parsed = ColourPack::parse(&text).unwrap();
        assert_eq!(parsed, pack, "{text}");
        assert_eq!(parsed.to_text(), text);
        assert!(
            text.contains("region cart 01C340 64 4 2\n1111\n.a\n"),
            "{text}"
        );
        assert!(text.contains("region cart 003000.2 64 1 1\n1\n"), "{text}");
        assert!(text.contains("writer cart 004321 a\n"), "{text}");
    }

    #[test]
    fn sprite_groups_round_trip_and_colour_by_shade() {
        let mut pack = sample();
        let cel = |start, width, height| Cel {
            source: PackSource::Cart,
            start,
            width,
            height,
        };
        pack.groups_mut().push(Group {
            name: "sonic run".into(),
            shades: [None, Some(1), None, Some(36)],
            cels: vec![cel(0x100 * 4 + 2, 3, 2), cel(0x8000 * 4, 40, 39)],
        });
        pack.groups_mut().push(Group::default());
        let text = pack.to_text();
        assert!(
            text.contains("group sonic-run .1.a\ncel cart 000100.2 3 2\ncel cart 008000 40 39\n"),
            "{text}"
        );
        let parsed = ColourPack::parse(&text).unwrap();
        // The empty group is not saved; names lose their spaces.
        assert_eq!(parsed.groups().len(), 1);
        assert_eq!(parsed.groups()[0].name, "sonic-run");
        assert_eq!(parsed.groups()[0].cels, pack.groups()[0].cels);
        assert_eq!(parsed.group_of(&cel(0x8000 * 4, 40, 39)), Some(0));

        // Byte 0x41 is values 1, 0, 0, 1; byte 0x42 is 3, 3, 2, 2.
        let mut bytes = vec![0u8; 0x100];
        bytes[0x41] = 0b01_00_00_01;
        bytes[0x42] = 0b11_11_10_10;
        let frame = cel(0x41 * 4, 8, 1);
        let mut pack = ColourPack::default();
        pack.set_pixel(PackSource::Cart, 0x42, 2, Some(9));
        let shades = [None, Some(1), None, Some(2)];
        assert!(pack.apply_shades(&frame, &bytes, [None; 4], shades));
        let ramps: Vec<_> = frame
            .pixels()
            .map(|(o, p)| pack.pixel_ramp(PackSource::Cart, o, p))
            .collect();
        assert_eq!(
            ramps,
            [Some(1), None, None, Some(1), Some(2), Some(2), Some(9), None]
        );
        // Clearing value 1's ramp removes it; hand-painted pixels stay.
        let cleared = [None, None, None, Some(2)];
        assert!(pack.apply_shades(&frame, &bytes, shades, cleared));
        assert!(!pack.apply_shades(&frame, &bytes, cleared, cleared));
        assert_eq!(pack.painted_pixels(), 3);

        // Removing a ramp clears it from group shades too.
        let mut pack = parsed;
        pack.remove_ramp(36);
        assert_eq!(pack.groups()[0].shades, [None, Some(1), None, None]);
    }

    #[test]
    fn rejects_bad_cart_sizes_and_offsets_without_panicking() {
        let pack = |body: &str| ColourPack::parse(&format!("{FORMAT_HEADER}
{body}"));
        assert!(pack("cart 0 FFFFFFFFFFFFFFF
").is_err());
        assert!(pack("cart 0 1234
").is_err());
        assert!(pack("cart 0 8000
").is_ok());
        for body in [
            "region cart 4000000000000000 64 1 1
1
",
            "region cart 8000 1 1 1
1
",
            "region cart 0 4611686018427387904 1 2
.
1
",
            "group g ....
cel cart 4000000000000000 1 1
",
            "writer cart 40000000 1
",
            "writer cart 8000 1
",
        ] {
            assert!(pack(&format!("cart 0 8000
{body}")).is_err(), "{body}");
        }
    }

    #[test]
    fn group_errors_name_their_line() {
        let head = "gc-colour-pack 1\ncart 1 8000\nramp 1 x 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0\n";
        for (rest, expected) in [
            ("cel cart 0 1 1\n", "line 4: 'cel' must follow a 'group'"),
            ("group g ..1\n", "line 4: group shades are 4"),
            ("group g ...2\ncel cart 0 1 1\n", "ramp '2' is used but not defined"),
            ("group g ...1\ncel cart 0.2 255 1\n", "line 5: cel must be"),
            ("group g ...1\ncel cart 7FC0 1 2\n", "line 5: cel must be"),
        ] {
            let error = ColourPack::parse(&format!("{head}{rest}")).unwrap_err();
            assert!(error.contains(expected), "{error:?} lacks {expected:?}");
        }
    }

    #[test]
    fn hand_written_regions_use_their_own_stride() {
        let text = "gc-colour-pack 1\ncart 1234ABCD 40000\nramp 2 red 1,0,0 2,0,0 3,0,0 4,0,0 5,0,0\n\
                    region cart 000010.1 2 3 2\n2.2\n.2\n";
        let pack = ColourPack::parse(text).unwrap();
        assert_eq!(pack.pixel_ramp(PackSource::Cart, 0x10, 1), Some(2));
        assert_eq!(pack.pixel_ramp(PackSource::Cart, 0x10, 3), Some(2));
        // Row 1 starts 2 bytes later: pixel 1 + 8 + 1 = byte 0x12, pixel 2.
        assert_eq!(pack.pixel_ramp(PackSource::Cart, 0x12, 2), Some(2));
        assert_eq!(pack.painted_pixels(), 3);
    }

    #[test]
    fn errors_name_their_line() {
        let cases = [
            ("nope\n", "line 1"),
            (
                "gc-colour-pack 1\ncart 1 40000\nbogus\n",
                "line 3: unknown keyword",
            ),
            (
                "gc-colour-pack 1\ncart 1 40000\nramp 1 x 1,2,3\n",
                "line 3: a ramp needs exactly 5",
            ),
            (
                "gc-colour-pack 1\ncart 1 40000\nregion cart 0 64 2 1\n1\n",
                "ramp '1' is used but not defined",
            ),
            (
                "gc-colour-pack 1\ncart 1 8000\nramp 1 x 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0\nregion cart 8000 64 1 1\n1\n",
                "line 4: offset outside the cart",
            ),
            (
                "gc-colour-pack 1\ncart 1 8000\nregion cart 0 64 1 2\n.\n",
                "line 3: region needs 2 rows",
            ),
            ("gc-colour-pack 1\nname x\n", "missing 'cart"),
        ];
        for (text, expected) in cases {
            let error = ColourPack::parse(text).unwrap_err();
            assert!(error.contains(expected), "{error:?} lacks {expected:?}");
        }
    }

    #[test]
    fn removing_a_ramp_erases_its_paint() {
        let mut pack = sample();
        assert_eq!(pack.ramp_usage(36), (2, 1));
        pack.remove_ramp(36);
        assert_eq!(pack.ramp_usage(36), (0, 0));
        assert_eq!(pack.painted_pixels(), 5);
        assert!(ColourPack::parse(&pack.to_text()).is_ok());
        assert_eq!(pack.free_ramp(), Some(2));
    }
}
