//! A level's whole plan, read from the cartridge: every segment reachable
//! from the start, through the game's level tables in ROM bank `27`
//! (`21:60F7` reads them the same way; see the design doc).

use super::explore::{MAX_SEGMENTS, Record, Segment};

/// The bank holding the level tables, at file offset `27 × 2000`, mapped at
/// CPU `8000` while the game reads them.
const BANK_OFFSET: usize = 0x27 * 0x2000;
const BANK_BASE: usize = 0x8000;
const BANK_SIZE: usize = 0x2000;
/// Bytes of a segment record used here (the full record is 18).
const RECORD_LEN: usize = 15;
/// Levels per episode, and episodes.
const LEVELS: u8 = 5;
const EPISODES: u8 = 3;

pub(super) type Plan = [Option<Segment>; MAX_SEGMENTS];

/// The big-endian word at CPU `address` in the bank.
fn word(bank: &[u8], address: usize) -> Option<usize> {
    let at = address.checked_sub(BANK_BASE)?;
    let bytes = bank.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
}

/// The record of segment `index` of the level whose segment pointers start
/// at `table`, if it lies in the bank.
fn record(bank: &[u8], table: usize, index: usize) -> Option<Segment> {
    let pointer = word(bank, table.checked_add(2 * index)?)?;
    let at = pointer.checked_sub(BANK_BASE)?;
    let r: &[u8; RECORD_LEN] = bank.get(at..at.checked_add(RECORD_LEN)?)?.try_into().ok()?;
    Some(Segment::from(Record {
        width: r[0],
        length: r[1],
        flags: r[2],
        doors: [r[4], r[5], r[6]],
        targets: [r[7], r[8], r[9]],
        behind: [r[13], r[14]],
    }))
}

/// Every segment of `level` (episode in the high nibble, level in the low)
/// reachable from segment 0, or `None` if `rom` holds no such level.
pub(super) fn read_plan(rom: &[u8], level: u8) -> Option<Plan> {
    let (episode, number) = (level >> 4, level & 0x0F);
    if !(1..=EPISODES).contains(&episode) || !(1..=LEVELS).contains(&number) {
        return None;
    }
    let bank = rom.get(BANK_OFFSET..BANK_OFFSET + BANK_SIZE)?;
    let index = usize::from((episode - 1) * LEVELS + number - 1);
    let table = word(bank, BANK_BASE + 2 * index)?;
    let mut plan: Plan = [None; MAX_SEGMENTS];
    let mut queue = vec![0u8];
    while let Some(segment) = queue.pop() {
        let slot = usize::from(segment);
        if slot >= MAX_SEGMENTS || plan[slot].is_some() {
            continue;
        }
        let Some(found) = record(bank, table, slot) else {
            continue;
        };
        queue.extend(found.links());
        plan[slot] = Some(found);
    }
    plan[0].is_some().then_some(plan)
}

#[cfg(test)]
mod tests {
    use super::super::explore::{EXIT, NONE};
    use super::*;

    /// A ROM whose level 11 has segments 0 → 1 → exit, and whose level 12
    /// table points outside the bank.
    fn rom() -> Vec<u8> {
        let mut rom = vec![0; 0x20_0000];
        let bank = &mut rom[BANK_OFFSET..BANK_OFFSET + BANK_SIZE];
        let put = |bank: &mut [u8], address: usize, bytes: &[u8]| {
            bank[address - BANK_BASE..][..bytes.len()].copy_from_slice(bytes);
        };
        put(bank, 0x8000, &[0x81, 0x00, 0xFF, 0xF0]);
        put(bank, 0x8100, &[0x82, 0x00, 0x82, 0x20]);
        let mut first = [NONE; 18];
        first[..4].copy_from_slice(&[11, 9, 0x04, 0x11]);
        first[4] = 0x68;
        first[7] = 1;
        put(bank, 0x8200, &first);
        let mut second = [NONE; 18];
        second[..4].copy_from_slice(&[1, 6, 0x10, 0x31]);
        second[7] = EXIT;
        second[13] = 0;
        put(bank, 0x8220, &second);
        rom
    }

    #[test]
    fn reads_every_segment_reachable_from_the_start() {
        let plan = read_plan(&rom(), 0x11).unwrap();
        let first = plan[0].unwrap();
        assert_eq!((first.width, first.length), (11, 9));
        assert_eq!(
            first.doors[0].map(|d| (d.lane, d.locked, d.target)),
            Some((8, false, 1))
        );
        let corridor = plan[1].unwrap();
        assert_eq!(
            corridor.doors[0].map(|d| (d.lane, d.locked, d.target)),
            Some((0, false, EXIT)),
            "a corridor's open end, not a locked door"
        );
        assert_eq!(plan.iter().flatten().count(), 2);
    }

    #[test]
    fn bad_tables_and_levels_give_nothing_and_never_panic() {
        let rom = rom();
        assert_eq!(read_plan(&rom, 0x12), None, "table outside the bank");
        for level in [0x00, 0x10, 0x16, 0x41, 0xFF] {
            assert_eq!(read_plan(&rom, level), None, "level {level:02X}");
        }
        for len in [0, BANK_OFFSET, BANK_OFFSET + 0x101, BANK_OFFSET + 0x221] {
            assert_eq!(read_plan(&rom[..len], 0x11), None, "ROM cut to {len:X}");
        }
        let mut corrupt = rom.clone();
        corrupt[BANK_OFFSET..BANK_OFFSET + BANK_SIZE].fill(0xFF);
        assert_eq!(read_plan(&corrupt, 0x11), None);
        // Segment 0's door leads past the last segment kept, and it lies
        // behind itself.
        let mut odd = rom;
        let first = BANK_OFFSET + 0x200;
        odd[first + 7] = 0x80;
        odd[first + 13] = 0;
        let plan = read_plan(&odd, 0x11).unwrap();
        assert_eq!(
            plan.iter().flatten().count(),
            1,
            "segment 1 is no longer linked"
        );
    }
}
