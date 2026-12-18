//! Duke Nukem 3D automap (prototype, display only).
//!
//! The levels are mazes of rooms and corridors ("segments") joined by
//! doors, and the game has no map. This draws one from what Duke has seen:
//! each vblank in play it records the segment he stands in from the game's
//! copy of its record in RAM (size, doors and where they lead, the way
//! back), so the map fills in as he explores.
//!
//! - In play, the top right corner shows the current segment to scale with
//!   Duke as an arrow toward the far wall (the view always faces it) and
//!   its doors: cyan to a segment not visited yet, grey to one visited, red
//!   locked, green the level exit.
//! - While paused, the screen above the status bar shows the level map: the
//!   whole level, read from the cartridge's level tables when it starts, as
//!   a dot per segment (rooms larger than corridors) and lines for the doors
//!   between them; where Duke has been is bright, the rest dim, and his
//!   segment blinks. It is a diagram, not to scale: the start is at the
//!   bottom and each row is one link further on.
//!
//! A segment is recorded only when its record in RAM is the same as at the
//! last vblank, so a vblank that falls while the game copies a new record
//! cannot store half of one. The overlay is drawn after any colour pack;
//! the game is unchanged.

mod draw;
mod explore;
mod layout;
mod level;

use gc_core::enhance::{Enhancement, PresentCtx, StateSection, VblankCtx};
use gc_core::presentation::FrameOwner;

use super::{GAMEPLAY, MODE, PAUSE, TRANSITION};
use crate::state_io::Reader;
use draw::Canvas;
use explore::{Explored, Snapshot, snapshot};
use level::{Plan, read_plan};

/// Enhancement id of the automap patch.
pub const ID: &str = "duke-nukem-3d/automap";
const STATE_TAG: &str = "duke-automap";
/// Vblanks per half blink of Duke's segment on the level map.
const BLINK: u8 = 16;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AutoMap {
    /// The game's mode byte at the last vblank.
    mode: u8,
    /// Vblanks counted, for the blink.
    tick: u8,
    /// The segment record in RAM at the last vblank, in gameplay.
    last: Option<Snapshot>,
    explored: Explored,
    /// The whole of the explored level from the cartridge, with the level
    /// it was read for. Not saved: it is read again after a load.
    plan: Option<(u8, Box<Plan>)>,
}

impl AutoMap {
    fn own_section(sections: &[StateSection]) -> Option<&StateSection> {
        sections.iter().find(|s| s.tag == STATE_TAG)
    }

    fn encode(&self) -> Vec<u8> {
        let mut data = vec![self.mode, self.tick, u8::from(self.last.is_some())];
        data.extend(self.last.unwrap_or_default());
        data.extend(self.explored.encode());
        data
    }

    fn decode(data: &[u8]) -> Option<AutoMap> {
        let mut r = Reader(data);
        let (mode, tick, present) = (r.u8()?, r.u8()?, r.flag()?);
        let last: Snapshot = r.take()?;
        let last = match present {
            true => Some(last),
            false if last == Snapshot::default() => None,
            false => return None,
        };
        Some(AutoMap {
            mode,
            tick,
            last,
            explored: Explored::decode(r.0)?,
            plan: None,
        })
    }
}

impl Enhancement for AutoMap {
    fn id(&self) -> &'static str {
        ID
    }

    fn at_vblank(&mut self, ctx: &VblankCtx) {
        self.mode = ctx.ram[MODE];
        self.tick = self.tick.wrapping_add(1);
        let now = (self.mode == GAMEPLAY).then(|| snapshot(ctx.ram));
        if now.is_some() && now == self.last {
            self.explored.observe(ctx.ram);
        }
        self.last = now;
        let level = self.explored.level;
        if level != 0 && self.plan.as_ref().is_none_or(|(read, _)| *read != level) {
            let plan = ctx.rom.and_then(|rom| read_plan(rom, level));
            self.plan = plan.map(|plan| (level, Box::new(plan)));
        }
    }

    fn overlay(&self, ctx: &PresentCtx, rgba: &mut [u8]) {
        if ctx.owner == FrameOwner::Bios {
            return;
        }
        let mut canvas = Canvas::new(rgba);
        match self.mode {
            GAMEPLAY | TRANSITION => draw::room_panel(&mut canvas, &self.explored),
            PAUSE => {
                let blink = (self.tick / BLINK).is_multiple_of(2);
                let plan = self.plan.as_ref().map(|(_, plan)| &**plan);
                draw::level_map(&mut canvas, &self.explored, plan, blink);
            }
            _ => {}
        }
    }

    fn reset(&mut self) {
        *self = AutoMap::default();
    }

    fn save_state(&self) -> Option<(&'static str, Vec<u8>)> {
        Some((STATE_TAG, self.encode()))
    }

    fn state_tag(&self) -> Option<&'static str> {
        Some(STATE_TAG)
    }

    fn check_state(
        &self,
        sections: &[StateSection],
        _frame: u64,
        _cycles: u64,
    ) -> Result<(), String> {
        match Self::own_section(sections) {
            Some(section) if Self::decode(&section.data).is_none() => {
                Err(format!("{STATE_TAG}: damaged section"))
            }
            _ => Ok(()),
        }
    }

    fn load_state(&mut self, sections: &[StateSection], _frame: u64, _cycles: u64) {
        *self = Self::own_section(sections)
            .and_then(|s| Self::decode(&s.data))
            .unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::InputState;

    fn vblank(map: &mut AutoMap, ram: &[u8; gc_core::bus::RAM_SIZE]) {
        map.at_vblank(&VblankCtx {
            ram,
            input: &InputState::default(),
            rom: None,
        });
    }

    #[test]
    fn a_segment_is_recorded_once_its_record_is_steady() {
        let mut ram = explore::tests::first_room();
        ram[MODE] = GAMEPLAY;
        let mut map = AutoMap::default();
        vblank(&mut map, &ram);
        assert_eq!(map.explored.at, None, "one vblank is not enough");
        vblank(&mut map, &ram);
        assert!(map.explored.at.is_some());
        // Half copied: the size changed but not yet the segment index.
        ram[0xC3] = 14;
        vblank(&mut map, &ram);
        assert_eq!(map.explored.current().map(|(_, s)| s.width), Some(11));
    }

    #[test]
    fn state_round_trips_and_damage_is_refused() {
        let mut ram = explore::tests::first_room();
        ram[MODE] = GAMEPLAY;
        let mut map = AutoMap::default();
        for _ in 0..3 {
            vblank(&mut map, &ram);
        }
        let data = map.encode();
        assert_eq!(AutoMap::decode(&data), Some(map));
        for n in 0..data.len() {
            assert_eq!(AutoMap::decode(&data[..n]), None, "truncated to {n}");
        }
        let mut absent = AutoMap::default().encode();
        absent[3] = 1;
        assert_eq!(AutoMap::decode(&absent), None, "no snapshot but its bytes");
    }
}
