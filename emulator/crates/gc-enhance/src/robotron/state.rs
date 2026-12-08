//! Robotron's save-state section: the slides, the pending draw, the extra
//! render in progress and the HUD.

use super::*;

/// Version 2 added the HUD; version 1 (no HUD) still loads.
pub(super) const STATE_VERSION: u8 = 2;

impl RobotronHighRefresh {
    pub(super) fn tag(&self) -> &'static str {
        if self.present {
            STATE_TAG
        } else {
            HUD_STATE_TAG
        }
    }

    /// Layout: version, last render, ordinals, tracks, the pending draw, the
    /// extra render in progress if any, then the HUD.
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut w = vec![STATE_VERSION];
        put_option(&mut w, self.last_render);
        let mut ordinals: Vec<_> = self.ordinals.iter().map(|(&k, &v)| (k, v)).collect();
        ordinals.sort_unstable();
        w.push(ordinals.len() as u8);
        for (caller, count) in ordinals {
            w.extend_from_slice(&caller.to_be_bytes());
            w.push(count);
        }
        w.push(self.tracks.len() as u8);
        for t in &self.tracks {
            w.extend_from_slice(&t.key.0.to_be_bytes());
            w.extend_from_slice(&[t.key.1, t.raw.0, t.raw.1]);
            w.extend_from_slice(&t.pos.0.to_be_bytes());
            w.extend_from_slice(&t.pos.1.to_be_bytes());
            w.extend_from_slice(&t.updated.to_be_bytes());
            w.extend_from_slice(&t.interval.to_be_bytes());
            put_option(&mut w, t.last_move);
            w.extend_from_slice(&t.seen.to_be_bytes());
        }
        match self.pending {
            Some(p) => {
                w.push(1);
                w.extend_from_slice(&p.sp.to_be_bytes());
                w.extend_from_slice(&[p.raw.0, p.raw.1, p.shown.0, p.shown.1]);
            }
            None => w.push(0),
        }
        match &self.extra {
            Some(extra) => {
                w.push(1);
                w.extend_from_slice(&extra.call.entry_sp.to_be_bytes());
                w.extend_from_slice(&extra.call.start_frame.to_be_bytes());
                w.extend_from_slice(&extra.call.start_cycle.to_be_bytes());
                w.push(extra.registers.base);
                w.extend_from_slice(&extra.registers.file);
                w.push(extra.registers.ps1);
                w.extend_from_slice(&extra.resume.to_be_bytes());
            }
            None => w.push(0),
        }
        match self.hud.drawn {
            Some(drawn) => {
                w.push(1);
                w.extend_from_slice(&drawn.inputs);
                w.extend_from_slice(&drawn.text);
                w.extend_from_slice(&drawn.registers);
                w.extend_from_slice(&drawn.frame.to_be_bytes());
            }
            None => w.push(0),
        }
        match self.hud.drawing {
            Some(drawing) => {
                w.push(1);
                w.extend_from_slice(&drawing.sp.to_be_bytes());
                w.extend_from_slice(&drawing.inputs);
                match drawing.registers {
                    Some(registers) => {
                        w.push(1);
                        w.extend_from_slice(&registers);
                    }
                    None => w.push(0),
                }
                w.extend_from_slice(&drawing.frame.to_be_bytes());
            }
            None => w.push(0),
        }
        w
    }

    pub(super) fn decode(&self, data: &[u8], frame: u64, cycles: u64) -> Result<Self, String> {
        let bad = || format!("bad {STATE_TAG} section");
        let mut r = Reader(data);
        let restored = self.decode_fields(&mut r, frame, cycles).ok_or_else(bad)?;
        if !r.0.is_empty() {
            return Err(bad());
        }
        Ok(restored)
    }

    fn decode_fields(&self, r: &mut Reader, frame: u64, cycles: u64) -> Option<Self> {
        let version = r.u8()?;
        if !(1..=STATE_VERSION).contains(&version) {
            return None;
        }
        let mut restored = Self::with(self.slot, self.present);
        restored.detached = self.detached;
        restored.last_render = r.option()?;
        if restored.last_render.is_some_and(|f| f > frame) {
            return None;
        }
        for _ in 0..r.u8()? {
            let caller = r.u16()?;
            let count = r.u8()?;
            restored.ordinals.insert(caller, count);
        }
        let count = usize::from(r.u8()?);
        if count > MAX_TRACKS {
            return None;
        }
        for _ in 0..count {
            restored.tracks.push(decode_track(r, frame)?);
        }
        if r.flag()? {
            let pending = Pending {
                sp: r.u16()?,
                raw: (r.u8()?, r.u8()?),
                shown: (r.u8()?, r.u8()?),
            };
            // A draw's return address is in on-chip RAM.
            if usize::from(pending.sp) + 2 > RAM_SIZE {
                return None;
            }
            restored.pending = Some(pending);
        }
        if r.flag()? {
            restored.extra = Some(decode_extra(r, frame, cycles)?);
        }
        if version >= 2 {
            decode_hud(r, &mut restored.hud, frame)?;
        }
        // The HUD skip alone has no presentation state.
        let presenting = !restored.tracks.is_empty()
            || !restored.ordinals.is_empty()
            || restored.last_render.is_some()
            || restored.pending.is_some()
            || restored.extra.is_some();
        if presenting && !self.present {
            return None;
        }
        Some(restored)
    }
}

fn put_option(w: &mut Vec<u8>, value: Option<u64>) {
    w.push(u8::from(value.is_some()));
    w.extend_from_slice(&value.unwrap_or(0).to_be_bytes());
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|[b]| b)
    }

    fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_be_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_be_bytes)
    }

    fn i32(&mut self) -> Option<i32> {
        self.take().map(i32::from_be_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_be_bytes)
    }

    fn flag(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn option(&mut self) -> Option<Option<u64>> {
        let present = self.flag()?;
        let value = self.u64()?;
        match (present, value) {
            (false, 0) => Some(None),
            (true, value) => Some(Some(value)),
            (false, _) => None,
        }
    }
}

/// One tracked sprite, checked against `frame`.
fn decode_track(r: &mut Reader, frame: u64) -> Option<Track> {
    let key = (r.u16()?, r.u8()?);
    let raw = (r.u8()?, r.u8()?);
    let pos = (r.i32()?, r.i32()?);
    let track = Track {
        key,
        raw,
        pos,
        updated: r.u64()?,
        interval: r.u32()?,
        last_move: r.option()?,
        seen: r.u64()?,
    };
    let times = [track.updated, track.seen]
        .into_iter()
        .chain(track.last_move)
        .all(|t| t <= frame);
    let intervals = (MIN_STEP as u32 * FIX as u32)..=(MAX_STEP as u32 * FIX as u32);
    let to = fixed(raw);
    let near = |p: i32, t: i32| p.abs_diff(t) <= (CELL * FIX) as u32;
    if !times || !intervals.contains(&track.interval) || !near(pos.0, to.0) || !near(pos.1, to.1) {
        return None;
    }
    Some(track)
}

/// The extra render in progress, checked against `frame` and `cycles`.
fn decode_extra(r: &mut Reader, frame: u64, cycles: u64) -> Option<Extra> {
    let call = DrawOnlyCall {
        entry_sp: r.u16()?,
        start_frame: r.u64()?,
        start_cycle: r.u64()?,
        draw_only: true,
    };
    let base = r.u8()?;
    let file = r.take::<16>()?;
    let ps1 = r.u8()?;
    let resume = r.u16()?;
    if usize::from(base) + 16 > REGISTER_RAM_SIZE
        || call.start_frame > frame
        || call.start_cycle > cycles
    {
        return None;
    }
    Some(Extra {
        call,
        registers: Registers { base, file, ps1 },
        resume,
    })
}

/// The HUD's last drawing and the one in progress (version 2 on).
fn decode_hud(r: &mut Reader, hud: &mut Hud, frame: u64) -> Option<()> {
    if r.flag()? {
        hud.drawn = Some(HudDrawn {
            inputs: r.take()?,
            text: r.take()?,
            registers: r.take()?,
            frame: r.u64()?,
        });
    }
    if r.flag()? {
        let sp = r.u16()?;
        let inputs = r.take()?;
        let registers = if r.flag()? { Some(r.take()?) } else { None };
        let drawn_frame = r.u64()?;
        if usize::from(sp) + 2 > RAM_SIZE || drawn_frame > frame {
            return None;
        }
        hud.drawing = Some(HudDrawing {
            sp,
            inputs,
            registers,
            frame: drawn_frame,
        });
    }
    if hud.drawn.is_some_and(|drawn| drawn.frame > frame) {
        return None;
    }
    Some(())
}
