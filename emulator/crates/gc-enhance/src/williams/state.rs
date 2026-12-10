//! The save-state section: encoding, decoding and its checks.

use super::*;

pub(super) const STATE_VERSION: u8 = 2;
/// Most items a game lists (Sinistar: up to 112, every record live); counts
/// are stored in a byte. `every_list_fits_the_state` checks each game.
const MAX_ITEMS: usize = 128;

impl WilliamsHighRefresh {
    /// Layout: version, page, last flip, last extra, tick, period, the gate
    /// timer, the pace, current and previous positions, `after_still`,
    /// `native_moved`, then
    /// the render in progress if any.
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut w = vec![STATE_VERSION, self.last_page];
        for value in [
            self.last_flip,
            self.last_extra,
            self.clock.tick_cycle,
            self.clock.period,
            self.gate.last_count.map(u64::from),
            self.gate.last_irq,
            self.gate.irq_period,
            self.gate.last_tick,
            self.gate.slide_start,
            self.pace.start,
            self.pace.hold_until,
        ] {
            put_option(&mut w, value);
        }
        w.push(u8::from(self.pace.ungated));
        for value in [self.pace.work, self.pace.irq, self.pace.halted] {
            w.extend_from_slice(&value.to_be_bytes());
        }
        put_items(&mut w, self.current.as_deref());
        put_items(&mut w, self.previous.as_deref());
        w.push(u8::from(self.after_still));
        w.push(u8::from(self.native_moved));
        let Some(render) = &self.render else {
            w.push(0);
            return w;
        };
        w.push(1);
        w.extend_from_slice(&render.call.entry_sp.to_be_bytes());
        w.extend_from_slice(&render.call.start_frame.to_be_bytes());
        w.extend_from_slice(&render.call.start_cycle.to_be_bytes());
        put_items(&mut w, Some(&render.truth));
        w.push(render.drawn.len() as u8);
        for &(addr, value) in &render.drawn {
            w.extend_from_slice(&addr.to_be_bytes());
            w.extend_from_slice(&value.to_be_bytes());
        }
        let Some(extra) = &render.extra else {
            w.push(0);
            return w;
        };
        w.push(1);
        w.push(extra.registers.base);
        w.extend_from_slice(&extra.registers.file);
        w.push(extra.registers.ps1);
        w.extend_from_slice(&extra.resume.to_be_bytes());
        w.push(extra.plan);
        w.push(extra.stage);
        let (phase, sp) = match extra.phase {
            Phase::Drawing => (0, 0),
            Phase::Flipping(sp) => (1, sp),
            Phase::After => (2, 0),
        };
        w.push(phase);
        w.extend_from_slice(&sp.to_be_bytes());
        w
    }

    pub(super) fn decode(&self, data: &[u8], frame: u64, cycles: u64) -> Result<Self, String> {
        let bad = || format!("bad {} section", self.spec.state_tag);
        let mut r = Reader(data);
        let restored = self.decode_fields(&mut r, cycles).ok_or_else(bad)?;
        let times_ok = [
            restored.clock.tick_cycle,
            restored.gate.last_irq,
            restored.gate.last_tick,
            restored.gate.slide_start,
            restored.pace.start,
        ]
        .iter()
        .all(|time| time.is_none_or(|time| time <= cycles))
            && [restored.last_flip, restored.last_extra]
                .iter()
                .all(|f| f.is_none_or(|f| f <= frame))
            && restored.render.as_ref().is_none_or(|render| {
                render.call.start_frame <= frame && render.call.start_cycle <= cycles
            });
        if !r.0.is_empty() || !times_ok {
            return Err(bad());
        }
        Ok(restored)
    }

    pub(super) fn decode_fields(&self, r: &mut Reader, cycles: u64) -> Option<Self> {
        // Version 1 had no `after_still`.
        let version = r.u8()?;
        if !(1..=STATE_VERSION).contains(&version) {
            return None;
        }
        let mut restored = Self::new(self.spec, self.slot);
        restored.detached = self.detached;
        restored.last_page = r.u8()?;
        if restored.last_page > 1 {
            return None;
        }
        restored.last_flip = r.option()?;
        restored.last_extra = r.option()?;
        restored.clock = TickClock {
            tick_cycle: r.option()?,
            period: r.option()?,
        };
        let last_count = match r.option()? {
            None => None,
            Some(count) => Some(u8::try_from(count).ok()?),
        };
        restored.gate = GateTimer {
            last_count,
            last_irq: r.option()?,
            irq_period: r.option()?,
            last_tick: r.option()?,
            slide_start: r.option()?,
        };
        if restored
            .gate
            .irq_period
            .is_some_and(|p| !TICK_PERIOD_RANGE.contains(&p))
        {
            return None;
        }
        restored.pace.start = r.option()?;
        restored.pace.hold_until = r.option()?;
        restored.pace.ungated = r.flag()?;
        restored.pace.work = r.u64()?;
        restored.pace.irq = r.u64()?;
        restored.pace.halted = r.u64()?;
        // Counters only grow while a pass is measured, so they never exceed
        // the machine's cycle count; a hold is at most one stock-length pass.
        let measured = restored
            .pace
            .work
            .checked_add(restored.pace.irq)?
            .checked_add(restored.pace.halted)?;
        if measured > cycles
            || restored
                .pace
                .hold_until
                .is_some_and(|until| until > cycles.saturating_add(64 * MAX_PASS))
        {
            return None;
        }
        restored.current = r.items()?;
        restored.previous = r.items()?;
        if version >= 2 {
            restored.after_still = r.flag()?;
            restored.native_moved = r.flag()?;
        } else {
            // Version 1 snapshotted at the render's start; its render in
            // progress (if any) then counts as a moving update.
            restored.native_moved = true;
        }
        if !r.flag()? {
            return Some(restored);
        }
        restored.render = Some(self.decode_render(r)?);
        Some(restored)
    }

    /// The render in progress: the draw-only call, the items it draws from
    /// and has drawn, and the extra render if one is running.
    fn decode_render(&self, r: &mut Reader) -> Option<Render> {
        let call = DrawOnlyCall {
            entry_sp: r.u16()?,
            start_frame: r.u64()?,
            start_cycle: r.u64()?,
            draw_only: false,
        };
        let truth = r.items()??;
        let count = usize::from(r.u8()?);
        if count > MAX_ITEMS {
            return None;
        }
        let drawn = (0..count)
            .map(|_| Some((r.u16()?, r.u16()?)))
            .collect::<Option<Vec<_>>>()?;
        let extra = if r.flag()? {
            let base = r.u8()?;
            let file = r.take::<16>()?;
            let ps1 = r.u8()?;
            let resume = r.u16()?;
            let plan = r.u8()?;
            let stage = r.u8()?;
            let phase = match (r.u8()?, r.u16()?) {
                (0, 0) => Phase::Drawing,
                (1, sp) => Phase::Flipping(sp),
                (2, 0) => Phase::After,
                _ => return None,
            };
            if usize::from(base) + 16 > REGISTER_RAM_SIZE
                || usize::from(stage) > self.spec.overlays.len()
            {
                return None;
            }
            Some(Extra {
                registers: Registers { base, file, ps1 },
                resume,
                plan,
                stage,
                phase,
            })
        } else {
            None
        };
        Some(Render {
            call: DrawOnlyCall {
                draw_only: extra.is_some(),
                ..call
            },
            truth,
            drawn,
            extra,
        })
    }
}

pub(super) fn put_option(w: &mut Vec<u8>, value: Option<u64>) {
    w.push(u8::from(value.is_some()));
    w.extend_from_slice(&value.unwrap_or(0).to_be_bytes());
}

fn put_items(w: &mut Vec<u8>, items: Option<&[Item]>) {
    let Some(items) = items else {
        w.push(0xFF);
        return;
    };
    w.push(items.len() as u8);
    for item in items {
        w.extend_from_slice(&item.addr.to_be_bytes());
        w.push(u8::from(item.wide));
        w.extend_from_slice(&item.modulus.to_be_bytes());
        w.extend_from_slice(&item.value.to_be_bytes());
    }
}

pub(super) struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    pub(super) fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    pub(super) fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|[b]| b)
    }

    pub(super) fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_be_bytes)
    }

    pub(super) fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_be_bytes)
    }

    pub(super) fn flag(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub(super) fn option(&mut self) -> Option<Option<u64>> {
        let present = self.flag()?;
        let value = self.u64()?;
        match (present, value) {
            (false, 0) => Some(None),
            (true, value) => Some(Some(value)),
            (false, _) => None,
        }
    }

    pub(super) fn items(&mut self) -> Option<Option<Vec<Item>>> {
        let count = self.u8()?;
        if count == 0xFF {
            return Some(None);
        }
        if usize::from(count) > MAX_ITEMS {
            return None;
        }
        let items = (0..count)
            .map(|_| {
                let addr = self.u16()?;
                let wide = self.flag()?;
                let modulus = self.u16()?;
                let value = self.u16()?;
                (usize::from(addr) + usize::from(wide) < RAM_SIZE).then_some(Item {
                    addr,
                    wide,
                    modulus,
                    value,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Some(items))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every record live: the longest list each game can give. Games mark
    /// an empty record differently (Joust with `FF`), so both fills are tried.
    #[test]
    fn every_list_fits_the_state() {
        for spec in [&games::DEFENDER, &games::JOUST, &games::SINISTAR] {
            let longest = [0xFF, 0x01]
                .map(|fill| {
                    let mut items = Vec::new();
                    (spec.positions)(&[fill; RAM_SIZE], &mut items);
                    items.len()
                })
                .into_iter()
                .max()
                .unwrap();
            assert!(longest > 0);
            assert!(longest <= MAX_ITEMS, "{longest} items");
        }
    }
}
