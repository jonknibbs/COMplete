//! What Duke has seen of the current level: the record of each segment (room
//! or corridor) he has stood in, as the game copies it into RAM, and where he
//! is now.

use gc_core::bus::RAM_SIZE;

use crate::state_io::Reader;

/// Segment indices kept; the largest level has 33 segments.
pub(super) const MAX_SEGMENTS: usize = 64;
/// A door or link target meaning "nothing there".
pub(super) const NONE: u8 = 0xFF;
/// A door target meaning "the level exit".
pub(super) const EXIT: u8 = 0xFE;

/// Level: episode in the high nibble, level in the low.
const LEVEL: usize = 0xC0;
const SEGMENT: usize = 0xC2;
const WIDTH: usize = 0xC3;
const LANE: usize = 0xC4;
const LENGTH: usize = 0xC5;
const DEPTH: usize = 0xC6;
const FLAGS: usize = 0xC7;
/// Far-wall doors 0-2: lane in bits 0-4, bit 7 locked.
const DOORS: usize = 0xC9;
/// Target segment of doors 0-2.
const TARGETS: usize = 0x0212;
/// Segment behind, from lane 1 and from the last lane.
const BEHIND: usize = 0x0215;

/// The RAM a segment is recorded from: [`Explored::observe`] reads only
/// these bytes.
const RECORD: [usize; 15] = [
    LEVEL,
    SEGMENT,
    WIDTH,
    LANE,
    LENGTH,
    DEPTH,
    FLAGS,
    DOORS,
    DOORS + 1,
    DOORS + 2,
    TARGETS,
    TARGETS + 1,
    TARGETS + 2,
    BEHIND,
    BEHIND + 1,
];

/// The bytes [`Explored::observe`] would record, to tell whether the game
/// has finished copying a segment's record (it is unchanged since the last
/// vblank).
pub(super) type Snapshot = [u8; RECORD.len()];

pub(super) fn snapshot(ram: &[u8; RAM_SIZE]) -> Snapshot {
    RECORD.map(|address| ram[address])
}

/// Format of the saved state.
const VERSION: u8 = 1;

/// A way out through a segment's far wall: a door, or the open end of a
/// corridor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Door {
    /// Lane, from 1 at the left; 0 for a corridor's open end.
    pub(super) lane: u8,
    pub(super) locked: bool,
    /// Segment it leads to, or [`EXIT`].
    pub(super) target: u8,
}

/// The fields of a segment record, in the order of the game's 18-byte
/// records in ROM (bytes 0-2, 4-9 and 13-14) and of its copy in RAM.
pub(super) struct Record {
    pub(super) width: u8,
    pub(super) length: u8,
    pub(super) flags: u8,
    /// Door bytes: lane in bits 0-4, bit 7 locked; [`NONE`] for none.
    pub(super) doors: [u8; 3],
    /// Door targets, [`NONE`] for none.
    pub(super) targets: [u8; 3],
    pub(super) behind: [u8; 2],
}

impl From<Record> for Segment {
    fn from(record: Record) -> Segment {
        let door = |n: usize| {
            let (byte, target) = (record.doors[n], record.targets[n]);
            (target != NONE).then_some(match byte {
                // A target with no door: the corridor goes on.
                NONE => Door {
                    lane: 0,
                    locked: false,
                    target,
                },
                _ => Door {
                    lane: byte & 0x1F,
                    locked: byte & 0x80 != 0,
                    target,
                },
            })
        };
        Segment {
            width: record.width,
            length: record.length,
            flags: record.flags,
            doors: [door(0), door(1), door(2)],
            behind: record.behind,
        }
    }
}

/// One segment, as Duke saw it or as the level's table describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Segment {
    /// Lanes across (1 for a corridor).
    pub(super) width: u8,
    /// Steps from the entry wall to the far wall.
    pub(super) length: u8,
    pub(super) flags: u8,
    pub(super) doors: [Option<Door>; 3],
    /// Segments behind the entry wall, from lane 1 and from the last lane,
    /// or [`NONE`].
    pub(super) behind: [u8; 2],
}

impl Segment {
    /// A 1-lane corridor that ends in a T-junction: door 1 leads off to the
    /// left, door 0 to the right.
    pub(super) fn junction(&self) -> bool {
        self.flags & 0x30 == 0x30
    }

    /// Segments this one leads to through a door (the exit excluded), then
    /// behind it.
    pub(super) fn links(&self) -> impl Iterator<Item = u8> + '_ {
        let doors = self.doors.iter().flatten().map(|door| door.target);
        doors
            .chain(self.behind)
            .filter(|&target| target != NONE && target != EXIT)
    }
}

/// Where Duke stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Position {
    pub(super) segment: u8,
    /// Lane, from 1 at the left.
    pub(super) lane: u8,
    /// Steps from the entry wall.
    pub(super) depth: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Explored {
    /// The level these segments belong to.
    pub(super) level: u8,
    pub(super) segments: [Option<Segment>; MAX_SEGMENTS],
    pub(super) at: Option<Position>,
}

impl Default for Explored {
    fn default() -> Self {
        Explored {
            level: 0,
            segments: [None; MAX_SEGMENTS],
            at: None,
        }
    }
}

impl Explored {
    /// Records the segment Duke stands in; call only during gameplay, when
    /// the game's copy of the segment record is current. A new level starts
    /// a new map.
    pub(super) fn observe(&mut self, ram: &[u8; RAM_SIZE]) {
        if ram[LEVEL] != self.level {
            *self = Explored {
                level: ram[LEVEL],
                ..Explored::default()
            };
        }
        let index = ram[SEGMENT];
        let Some(slot) = self.segments.get_mut(usize::from(index)) else {
            return;
        };
        let three = |at: usize| [ram[at], ram[at + 1], ram[at + 2]];
        *slot = Some(Segment::from(Record {
            width: ram[WIDTH],
            length: ram[LENGTH],
            flags: ram[FLAGS],
            doors: three(DOORS),
            targets: three(TARGETS),
            behind: [ram[BEHIND], ram[BEHIND + 1]],
        }));
        self.at = Some(Position {
            segment: index,
            lane: ram[LANE],
            depth: ram[DEPTH],
        });
    }

    /// The segment Duke stands in, with his position.
    pub(super) fn current(&self) -> Option<(Position, &Segment)> {
        let at = self.at?;
        let segment = self.segments.get(usize::from(at.segment))?.as_ref()?;
        Some((at, segment))
    }

    /// Whether Duke has stood in segment `index`.
    pub(super) fn visited(&self, index: u8) -> bool {
        self.segments
            .get(usize::from(index))
            .is_some_and(Option::is_some)
    }

    pub(super) fn encode(&self) -> Vec<u8> {
        let mut w = vec![VERSION, self.level];
        match self.at {
            Some(at) => w.extend_from_slice(&[1, at.segment, at.lane, at.depth]),
            None => w.extend_from_slice(&[0, 0, 0, 0]),
        }
        let visited: Vec<_> = self
            .segments
            .iter()
            .enumerate()
            .filter_map(|(index, segment)| Some((index, segment.as_ref()?)))
            .collect();
        w.push(u8::try_from(visited.len()).unwrap_or(0));
        for (index, segment) in visited {
            w.push(u8::try_from(index).unwrap_or(0));
            w.extend_from_slice(&[segment.width, segment.length, segment.flags]);
            w.extend_from_slice(&segment.behind);
            for door in segment.doors {
                match door {
                    Some(door) => {
                        w.extend_from_slice(&[1, door.lane, u8::from(door.locked), door.target]);
                    }
                    None => w.extend_from_slice(&[0, 0, 0, 0]),
                }
            }
        }
        w
    }

    /// The state [`Self::encode`] wrote, or `None` if `data` is not one.
    pub(super) fn decode(data: &[u8]) -> Option<Explored> {
        let mut r = Reader(data);
        if r.u8()? != VERSION {
            return None;
        }
        let mut explored = Explored {
            level: r.u8()?,
            ..Explored::default()
        };
        let present = r.flag()?;
        let [segment, lane, depth] = r.take()?;
        explored.at = match present {
            true => Some(Position {
                segment,
                lane,
                depth,
            }),
            false if segment == 0 && lane == 0 && depth == 0 => None,
            false => return None,
        };
        for _ in 0..r.u8()? {
            let slot = explored.segments.get_mut(usize::from(r.u8()?))?;
            if slot.is_some() {
                return None;
            }
            let [width, length, flags] = r.take()?;
            let behind = r.take()?;
            let mut doors = [None; 3];
            for door in &mut doors {
                let present = r.flag()?;
                let [lane, locked, target] = r.take()?;
                let locked = match locked {
                    0 | 1 => locked == 1,
                    _ => return None,
                };
                *door = match present {
                    true => Some(Door {
                        lane,
                        locked,
                        target,
                    }),
                    false if lane == 0 && !locked && target == 0 => None,
                    false => return None,
                };
            }
            *slot = Some(Segment {
                width,
                length,
                flags,
                doors,
                behind,
            });
        }
        r.0.is_empty().then_some(explored)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// L.A. Meltdown's first room: 11 lanes x 9 steps, one door at lane 8
    /// to segment 1; Duke at lane 2.
    pub(in super::super) fn first_room() -> Box<[u8; RAM_SIZE]> {
        let mut ram = Box::new([0; RAM_SIZE]);
        ram[LEVEL] = 0x11;
        ram[WIDTH] = 11;
        ram[LENGTH] = 9;
        ram[FLAGS] = 0x04;
        ram[LANE] = 2;
        ram[DOORS] = 0x68;
        ram[TARGETS..TARGETS + 3].copy_from_slice(&[0x01, NONE, NONE]);
        ram[BEHIND..BEHIND + 2].copy_from_slice(&[NONE, NONE]);
        ram
    }

    #[test]
    fn records_the_segment_duke_stands_in() {
        let mut explored = Explored::default();
        explored.observe(&first_room());
        let (at, segment) = explored.current().unwrap();
        assert_eq!(
            at,
            Position {
                segment: 0,
                lane: 2,
                depth: 0
            }
        );
        assert_eq!((segment.width, segment.length), (11, 9));
        assert_eq!(
            segment.doors[0],
            Some(Door {
                lane: 8,
                locked: false,
                target: 1
            })
        );
        assert_eq!(segment.doors[1], None);
        assert_eq!(segment.links().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn a_new_level_starts_a_new_map() {
        let mut explored = Explored::default();
        let mut ram = first_room();
        explored.observe(&ram);
        ram[SEGMENT] = 3;
        ram[LEVEL] = 0x12;
        explored.observe(&ram);
        assert!(!explored.visited(0));
        assert!(explored.visited(3));
    }

    #[test]
    fn state_round_trips_and_damage_is_refused() {
        let mut explored = Explored::default();
        let mut ram = first_room();
        explored.observe(&ram);
        ram[SEGMENT] = 1;
        ram[DOORS + 2] = 0x8C;
        ram[TARGETS + 2] = EXIT;
        explored.observe(&ram);
        let data = explored.encode();
        assert_eq!(Explored::decode(&data), Some(explored.clone()));
        assert_eq!(
            Explored::decode(&Explored::default().encode()),
            Some(Explored::default())
        );
        for n in 0..data.len() {
            assert_eq!(Explored::decode(&data[..n]), None, "truncated to {n}");
        }
        assert_eq!(
            Explored::decode(&[data.as_slice(), &[0]].concat()),
            None,
            "too long"
        );
        let mut twice = data.clone();
        twice[7] = 2;
        twice.extend_from_slice(&data[8..]);
        assert_eq!(Explored::decode(&twice), None, "a segment twice");
        let mut wrong = data.clone();
        wrong[0] = 9;
        assert_eq!(Explored::decode(&wrong), None, "unknown version");
    }
}
