//! Finds a sprite's animation frames from the ROM blits a game makes, so a
//! colour pack can colour every frame of a character at once.
//!
//! Each ROM blit names one [`Cel`] (a rectangle of artwork). Cels are linked
//! into one animation when:
//!
//! - **Twins:** two blits in a row draw different cels to the same place at
//!   the same size (e.g. Sonic Jam draws each frame from two banks).
//! - **Animation:** a blit draws a different cel where the same routine last
//!   drew a similar-sized cel, overlapping at least half of the smaller one.
//!   A cel redrawn unchanged in place links nothing, so static tiles stay
//!   apart; objects of very different size (a ring passing Sonic, the
//!   background restored behind him) are not linked either.

use std::collections::{HashMap, VecDeque};

use gc_core::cart::Cart;
use crate::colour_pack::{Cel, ColourPack, SHEET_ROW};
use gc_core::provenance::SourceBlit;

/// Draws remembered for linking; a few seconds of a busy game.
const RECENT: usize = 1024;

#[derive(Debug, Clone, Copy)]
struct Draw {
    cel: usize,
    to_ext: bool,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    routine: u32,
}

impl Draw {
    fn same_spot(&self, other: &Draw) -> bool {
        (self.to_ext, self.x, self.y, self.w, self.h, self.routine)
            == (other.to_ext, other.x, other.y, other.w, other.h, other.routine)
    }

    fn similar(&self, other: &Draw) -> bool {
        let close = |a: i32, b: i32| (a - b).abs() <= 4 || a.min(b) * 5 >= a.max(b) * 3;
        self.routine == other.routine
            && self.to_ext == other.to_ext
            && close(self.w, other.w)
            && close(self.h, other.h)
    }

    fn overlaps_half(&self, other: &Draw) -> bool {
        let w = (self.x + self.w).min(other.x + other.w) - self.x.max(other.x);
        let h = (self.y + self.h).min(other.y + other.h) - self.y.max(other.y);
        w > 0 && h > 0 && 2 * w * h >= (self.w * self.h).min(other.w * other.h)
    }
}

/// The cel a ROM blit read, in `probe`'s cartridge or the kernel, clipped to
/// its 256x256 bank sheet. `None` for other cartridges.
pub fn cel_of(blit: &SourceBlit, probe: &ColourPack, carts: &[Option<Cart>; 2]) -> Option<Cel> {
    let (source, bank) = probe.locate(blit.source, blit.bank_base, carts)?;
    let span = |first: u8, len: u16, reverse: bool| {
        let first = i32::from(first);
        let len = i32::from(len);
        let lo = if reverse { first - len + 1 } else { first };
        let (lo, hi) = (lo.max(0), (lo + len).min(256));
        (hi > lo).then_some((lo as usize, (hi - lo) as u16))
    };
    let (x, width) = span(blit.x, blit.width, blit.reverse_x)?;
    let (y, height) = span(blit.y, blit.height, blit.reverse_y)?;
    let cel = Cel {
        source,
        start: bank * 4 + y * SHEET_ROW + x,
        width,
        height,
    };
    cel.fits(probe.source_size(source)).then_some(cel)
}

/// Cels seen this session and how they are linked.
#[derive(Default)]
pub struct FrameLog {
    cels: Vec<Cel>,
    index: HashMap<Cel, usize>,
    /// Animation groups and twins.
    group: Sets,
    twin: Sets,
    /// Draw number (counting every recorded blit) each cel was last drawn at.
    drawn: Vec<u64>,
    draws: u64,
    recent: VecDeque<Draw>,
}

/// Disjoint sets of cel indices that also keep each set's members, so a
/// group is found without scanning every cel seen.
#[derive(Default)]
struct Sets {
    parent: Vec<usize>,
    /// Members of each set, held by its root.
    members: Vec<Vec<usize>>,
}

impl Sets {
    fn push(&mut self, i: usize) {
        self.parent.push(i);
        self.members.push(vec![i]);
    }

    fn root(&self, mut i: usize) -> usize {
        while self.parent[i] != i {
            i = self.parent[i];
        }
        i
    }

    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if a == b {
            return;
        }
        // The larger set's root stays, so each union moves the smaller list.
        let (keep, gone) = if self.members[a].len() >= self.members[b].len() {
            (a, b)
        } else {
            (b, a)
        };
        self.parent[gone] = keep;
        let moved = std::mem::take(&mut self.members[gone]);
        self.members[keep].extend(moved);
    }

    fn members(&self, i: usize) -> &[usize] {
        &self.members[self.root(i)]
    }
}

impl FrameLog {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Every cel seen, in first-seen order.
    pub fn cels(&self) -> &[Cel] {
        &self.cels
    }

    fn intern(&mut self, cel: Cel) -> usize {
        if let Some(&i) = self.index.get(&cel) {
            return i;
        }
        let i = self.cels.len();
        self.cels.push(cel);
        self.index.insert(cel, i);
        self.group.push(i);
        self.twin.push(i);
        self.drawn.push(0);
        i
    }

    /// When `cel` was last drawn, as a count of recorded blits (higher is
    /// later), including clipped draws of it. `None` if never seen.
    pub fn last_drawn(&self, cel: &Cel) -> Option<u64> {
        let &i = self.index.get(cel)?;
        // Clipped draws of a frame are linked to it.
        self.group
            .members(i)
            .iter()
            .filter(|&&j| cel.contains_cel(&self.cels[j]))
            .map(|&j| self.drawn[j])
            .max()
    }

    /// Adds one blit, linking its cel to earlier ones.
    pub fn record(&mut self, blit: &SourceBlit, probe: &ColourPack, carts: &[Option<Cart>; 2]) {
        let Some(cel) = cel_of(blit, probe, carts) else {
            return;
        };
        let cel = self.intern(cel);
        self.draws += 1;
        self.drawn[cel] = self.draws;
        let draw = Draw {
            cel,
            to_ext: blit.to_ext,
            x: i32::from(blit.dest_x),
            y: i32::from(blit.dest_y),
            w: i32::from(blit.width),
            h: i32::from(blit.height),
            routine: blit.routine,
        };
        if let Some(previous) = self.recent.back()
            && previous.cel != cel
            && previous.same_spot(&draw)
        {
            self.twin.union(previous.cel, cel);
        }
        if let Some(previous) = self
            .recent
            .iter()
            .rev()
            .find(|d| d.similar(&draw) && d.overlaps_half(&draw))
            && previous.cel != cel
        {
            self.group.union(previous.cel, cel);
        }
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back(draw);
    }

    /// The sprite frame holding a source pixel: the smallest seen cel holding
    /// it, widened to the largest linked cel around it (so a clipped draw
    /// gives the whole frame).
    pub fn cel_at(
        &self,
        source: crate::colour_pack::PackSource,
        offset: usize,
        pixel: u8,
    ) -> Option<Cel> {
        let smallest = self
            .cels
            .iter()
            .filter(|c| c.contains(source, offset, pixel))
            .min_by_key(|c| (c.area(), c.start))?;
        self.linked_in(&self.group, smallest)
            .into_iter()
            .filter(|c| c.contains_cel(smallest))
            .max_by_key(|c| (c.area(), std::cmp::Reverse(c.start)))
    }

    /// The cels linked to `cel` through `parents`, without those lying
    /// inside another of them, sorted.
    fn linked_in(&self, sets: &Sets, cel: &Cel) -> Vec<Cel> {
        let Some(&i) = self.index.get(cel) else {
            return vec![*cel];
        };
        let all: Vec<Cel> = sets.members(i).iter().map(|&j| self.cels[j]).collect();
        let mut out: Vec<Cel> = all
            .iter()
            .filter(|c| !all.iter().any(|o| o != *c && o.contains_cel(c)))
            .copied()
            .collect();
        out.sort();
        out
    }

    /// The frames linked to `cel` as one animation (twins included),
    /// clipped draws folded into their whole frame, sorted.
    pub fn group(&self, cel: &Cel) -> Vec<Cel> {
        self.linked_in(&self.group, cel)
    }

    /// `cel` and the cels drawn in its place alongside it.
    pub fn twins(&self, cel: &Cel) -> Vec<Cel> {
        self.linked_in(&self.twin, cel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colour_pack::PackSource;
    use gc_core::provenance::TagSource;

    fn blit(x: u8, y: u8, w: u16, h: u16, dest: (u8, u8), routine: u32) -> SourceBlit {
        SourceBlit {
            source: TagSource::Kernel,
            bank_base: 0x4000,
            x,
            y,
            width: w,
            height: h,
            reverse_x: false,
            reverse_y: false,
            to_ext: false,
            dest_x: dest.0,
            dest_y: dest.1,
            routine,
        }
    }

    fn cel(x: usize, y: usize, w: u16, h: u16) -> Cel {
        Cel {
            source: PackSource::Kernel,
            start: 0x4000 * 4 + y * SHEET_ROW + x,
            width: w,
            height: h,
        }
    }

    #[test]
    fn cels_clip_to_the_sheet_and_follow_reversed_reads() {
        let carts = [None, None];
        let probe = ColourPack::default();
        assert_eq!(
            cel_of(&blit(10, 20, 8, 4, (0, 0), 1), &probe, &carts),
            Some(cel(10, 20, 8, 4))
        );
        let mut reversed = blit(17, 23, 8, 4, (0, 0), 1);
        reversed.reverse_x = true;
        reversed.reverse_y = true;
        assert_eq!(
            cel_of(&reversed, &probe, &carts),
            Some(cel(10, 20, 8, 4))
        );
        assert_eq!(
            cel_of(&blit(250, 254, 16, 8, (0, 0), 1), &probe, &carts),
            Some(cel(250, 254, 6, 2))
        );
        // Another cartridge's artwork has no cel in this pack.
        let mut other = blit(0, 0, 8, 8, (0, 0), 1);
        other.source = TagSource::Cart(0);
        assert_eq!(cel_of(&other, &probe, &carts), None);
    }

    #[test]
    fn animation_frames_and_twins_link_but_tiles_and_props_do_not() {
        let carts = [None, None];
        let probe = ColourPack::default();
        let mut log = FrameLog::default();
        let mut add = |b: SourceBlit| log.record(&b, &probe, &carts);
        const HERO: u32 = 7;
        const TILES: u32 = 9;
        // Two static tiles redrawn in place every frame.
        for _ in 0..3 {
            add(blit(0, 100, 16, 16, (0, 0), TILES));
            add(blit(16, 100, 16, 16, (16, 0), TILES));
        }
        // The hero: frame A and its twin, then frame B (a different size)
        // nearby, and the tile behind him restored by the same routine.
        add(blit(0, 0, 38, 26, (60, 100), HERO));
        add(blit(64, 0, 38, 26, (60, 100), HERO));
        add(blit(0, 100, 16, 16, (70, 105), HERO));
        add(blit(0, 30, 40, 39, (58, 92), HERO));
        add(blit(64, 30, 40, 39, (58, 92), HERO));
        // A ring drawn over the hero by the same routine.
        add(blit(200, 0, 8, 8, (70, 110), HERO));
        // Frame B clipped by the screen edge: the same artwork, partly.
        add(blit(0, 30, 40, 30, (58, 92), HERO));

        let hero = log.group(&cel(0, 0, 38, 26));
        assert_eq!(
            hero,
            vec![
                cel(0, 0, 38, 26),
                cel(64, 0, 38, 26),
                cel(0, 30, 40, 39),
                cel(64, 30, 40, 39),
            ]
        );
        assert_eq!(
            log.twins(&cel(0, 30, 40, 39)),
            vec![cel(0, 30, 40, 39), cel(64, 30, 40, 39)]
        );
        assert_eq!(log.group(&cel(0, 100, 16, 16)), vec![cel(0, 100, 16, 16)]);
        assert_eq!(log.group(&cel(200, 0, 8, 8)), vec![cel(200, 0, 8, 8)]);

        // Picking a pixel of the clipped draw finds the whole frame.
        let (offset, pixel) = cel(0, 30, 40, 39).pixel_at(5, 5);
        assert_eq!(
            log.cel_at(PackSource::Kernel, offset, pixel),
            Some(cel(0, 30, 40, 39))
        );
        assert_eq!(log.cels().len(), 8);

        // The clipped draw came last, so it counts for its whole frame.
        let b = log.last_drawn(&cel(0, 30, 40, 39));
        assert!(b > log.last_drawn(&cel(64, 30, 40, 39)));
        assert!(log.last_drawn(&cel(64, 30, 40, 39)) > log.last_drawn(&cel(0, 0, 38, 26)));
        assert_eq!(log.last_drawn(&cel(1, 1, 1, 1)), None);
    }
}
