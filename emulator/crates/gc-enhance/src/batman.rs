//! Batman and Robin high refresh (experimental, emulator-only):
//! `batman-and-robin/high-refresh`.
//!
//! The game updates when its Timer 1 software timer expires (`20:41F7` sets
//! `$C0` bit 4, about 21 times a second) and draws everything in one routine,
//! `28:6017`, which returns at once on other main-loop passes. The renderer
//! changes almost no game state. On a pass that is not an update, once a
//! vblank has gone by since the last page flip, this sets `$C0` bit 4 for the
//! renderer call only (`21:601B call $43C9`). The extra render draws and flips,
//! and then every RAM write it made is undone except the page state, so logic
//! keeps its native rate.
//!
//! Motion is smoothed by drawing positions part-way between updates: the
//! camera (`$C4`/`$C6`), Batman (`02B0`/`02B2`) and every live object in the
//! list at `F90E` (X/Y words at +1/+3 of each record). Each native render
//! draws the previous update's positions and the extra renders slide towards
//! the current ones, so the picture runs one update (about 50 ms) behind the
//! game, as in Sonic Jam's high refresh. The knock-down streak (`28:6D71`,
//! drawn at the screen X in `$020D` while `$020C` bit 7 is set) slides the
//! same way. The true values are put back as soon
//! as the renderer returns. See `docs/batman-and-robin-design.md`.

use gc_core::cpu::StepInfo;
use gc_core::enhance::{Enhancement, GameView, StateSection, StepAction, StepCtx};

use crate::high_refresh::{DrawOnlyCall, TickClock, cart_bank_mapped, offset_back};

/// Enhancement id of the `batman-and-robin/high-refresh` patch.
pub const ID: &str = "batman-and-robin/high-refresh";

/// CPU speed (percent). One render takes about 0.54 vblank at 4x with DMA
/// timing; 6x leaves room for the update pass and busier scenes.
const OVERCLOCK: u32 = 600;

/// `21:601B call $43C9`: the gameplay main's call to the renderer.
const RENDER_CALL: u16 = 0x601B;
const RENDER_RETURN: u16 = 0x601E;
const STATE_BANK: u8 = 0x21;

/// `$C0` bit 4: this main-loop pass is a game update.
const UPDATE_FLAGS: usize = 0xC0;
const UPDATE_BIT: u8 = 0x10;
/// `$D0` bit 0: which page the renderer draws to next (toggled per flip).
const PAGE_FLAGS: usize = 0xD0;
/// BIOS display-page byte written by the flip service.
const BIOS_PAGE: usize = 0x94;

/// Timer 1 interrupts left until the game's next timer tick (the handler at
/// `20:57D0` reloads it with 10). The update gate opens on that tick, and
/// Timer 1 runs about four times a vblank.
const TICK_DIVIDER: usize = 0xB4;

/// An extra render is skipped when the next tick is this close, so that it
/// does not land just before the update's own render in the same vblank.
/// In the first scene, 0 gave 67 such double flips in 300 vblanks, 2 gave 23,
/// and 3 or more left some vblanks without a new picture.
const UPDATE_SOON: u8 = 2;

/// Fixed 16-bit positions the renderer reads: camera X/Y, Batman X/Y.
const FIXED_WORDS: [u16; 4] = [0x00C4, 0x00C6, 0x02B0, 0x02B2];
/// Live-object pointer list (big-endian words, ended by `0000` or `FFFF`).
const OBJECT_LIST: u16 = 0xF90E;
const MAX_OBJECTS: usize = 16;
/// Largest per-update step (px) that is smoothed; bigger jumps (spawns,
/// respawns, scene cuts) are drawn where they are.
const MAX_STEP: i32 = 24;
/// The streak drawn along the ground when an enemy is knocked down
/// (`28:6D71`): `$020C` is its flags (bit 7: shown, low bits: animation
/// frame) and `$020D`/`$020E` its screen X/Y bytes. It is kept as the word at
/// `$020C`, and only its X byte is smoothed, while it is shown at both
/// updates. It speeds up as it goes (40 px, then 50 px per update in level
/// 1), so it has its own step limit; a stale X when it first shows is never
/// smoothed, since bit 7 was clear.
const STREAK: u16 = 0x020C;
const STREAK_SHOWN: u8 = 0x80;
const STREAK_MAX_STEP: i32 = 64;
/// Updates further apart than this (machine cycles, about 10 vblanks at
/// stock speed) are not smoothed.
const MAX_PERIOD: u64 = 930_000;

/// The update gate's software timer: `$021C` is its slot in the BIOS timer
/// table at `$0150` (three bytes per slot: state, big-endian count). The
/// Timer 1 handler counts every active timer down once per ten interrupts
/// (`$B4` counts the interrupts left), and the first main-loop pass after the
/// timer expires is the next update.
const GATE_SLOT: usize = 0x021C;
const TIMER_TABLE: usize = 0x0150;
const TIMER_SLOTS: usize = 8;
const INTERRUPTS_PER_TICK: u64 = 10;
/// Plausible Timer 1 interrupt periods (machine cycles); about 23,800 in
/// gameplay. Gaps outside this range (state loads, pauses) are not used.
const IRQ_PERIOD_RANGE: std::ops::RangeInclusive<u64> = 2_000..=200_000;

/// Game time as the update gate sees it, from watching `$B4`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct GateTimer {
    /// `$B4` after the last step, or `None` before the first.
    last_count: Option<u8>,
    /// Cycle of the last Timer 1 interrupt (a change of `$B4`).
    last_irq: Option<u64>,
    /// Cycles between the last two interrupts that each counted down once.
    irq_period: Option<u64>,
    /// Cycle of the last tick (`$B4` reloaded).
    last_tick: Option<u64>,
    /// When the current slide started: the tick that opened the update, or
    /// the moment positions were found moved outside an update.
    slide_start: Option<u64>,
}

impl GateTimer {
    fn observe(&mut self, count: u8, cycle: u64) {
        let Some(last) = self.last_count.replace(count) else {
            return;
        };
        if count == last {
            return;
        }
        if count == last.wrapping_sub(1) {
            if let Some(irq) = self.last_irq {
                let gap = cycle.saturating_sub(irq);
                if IRQ_PERIOD_RANGE.contains(&gap) {
                    self.irq_period = Some(gap);
                }
            }
        } else if count > last {
            self.last_tick = Some(cycle);
        }
        self.last_irq = Some(cycle);
    }

    /// How far (0.0 to 1.0) `cycle` is through the current slide, which ends
    /// when the gate timer expires: `(count - 1) * 10 + $B4` interrupts after
    /// the last one, or at once if it has expired.
    fn fraction(&self, ram: &[u8], cycle: u64) -> Option<f64> {
        let (start, irq, period) = (self.slide_start?, self.last_irq?, self.irq_period?);
        let slot = usize::from(ram[GATE_SLOT]);
        if slot >= TIMER_SLOTS {
            return None;
        }
        let entry = TIMER_TABLE + 3 * slot;
        let count = u64::from(u16::from_be_bytes([ram[entry + 1], ram[entry + 2]]));
        let remaining = if ram[entry] == 0 || count == 0 {
            0
        } else {
            (count - 1) * INTERRUPTS_PER_TICK + u64::from(ram[TICK_DIVIDER])
        };
        if remaining == 0 {
            return Some(1.0);
        }
        let end = irq.checked_add(remaining.checked_mul(period)?)?;
        if end <= start || end - start > MAX_PERIOD {
            return None;
        }
        Some((cycle.saturating_sub(start) as f64 / (end - start) as f64).min(1.0))
    }
}

/// The positions one update left behind: (address, value) per word.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Positions {
    words: Vec<(u16, u16)>,
}

impl Positions {
    fn read(bus: &GameView) -> Self {
        let mut words: Vec<(u16, u16)> = FIXED_WORDS
            .iter()
            .chain(&[STREAK])
            .map(|&addr| (addr, read_word(bus, addr)))
            .collect();
        for index in 0..MAX_OBJECTS {
            let record = read_word(bus, OBJECT_LIST + 2 * index as u16);
            if record == 0 || record == 0xFFFF {
                break;
            }
            if !(0xE000..0xFFF0).contains(&record) {
                continue;
            }
            for offset in [1, 3] {
                let addr = record + offset;
                words.push((addr, read_word(bus, addr)));
            }
        }
        Self { words }
    }

    fn get(&self, addr: u16) -> Option<u16> {
        self.words
            .iter()
            .find(|&&(a, _)| a == addr)
            .map(|&(_, value)| value)
    }
}

/// The streak word (flags, X) to draw `fraction` of the way from `before` to
/// `now`: the current flags with X in between, if it was shown at both
/// updates and moved no more than its step limit.
fn streak_between(before: u16, now: u16, fraction: f64) -> Option<u16> {
    let [flags_before, x_before] = before.to_be_bytes();
    let [flags, x] = now.to_be_bytes();
    let step = i32::from(x) - i32::from(x_before);
    if flags_before & flags & STREAK_SHOWN == 0 || step == 0 || step.abs() > STREAK_MAX_STEP {
        return None;
    }
    let drawn = i32::from(x) - offset_back(step, fraction);
    Some(u16::from_be_bytes([flags, drawn as u8]))
}

fn read_word(bus: &GameView, addr: u16) -> u16 {
    u16::from_be_bytes([read_byte(bus, addr), read_byte(bus, addr.wrapping_add(1))])
}

fn read_byte(bus: &GameView, addr: u16) -> u8 {
    match addr {
        0x0000..=0x03FF => bus.ram()[usize::from(addr)],
        0xE000..=0xFFFF => bus.ext_ram()[usize::from(addr - 0xE000)],
        _ => 0,
    }
}

fn write_word(bus: &mut GameView, addr: u16, value: u16) {
    let [high, low] = value.to_be_bytes();
    for (addr, byte) in [(addr, high), (addr.wrapping_add(1), low)] {
        match addr {
            0x0000..=0x03FF => bus.ram_mut()[usize::from(addr)] = byte,
            0xE000..=0xFFFF => bus.ext_ram_mut()[usize::from(addr - 0xE000)] = byte,
            _ => {}
        }
    }
}

/// A render call in progress.
#[derive(Debug, Clone)]
struct Render {
    /// The call; an extra render is a draw-only one.
    call: DrawOnlyCall,
    /// True positions to put back on return.
    truth: Positions,
}

pub struct BatmanHighRefresh {
    slot: usize,
    render: Option<Render>,
    /// Vblank of the most recent page flip, native or extra.
    last_flip: Option<u64>,
    last_page: u8,
    /// Positions at the last update and at the one before, and when the
    /// updates' renders started.
    current: Option<Positions>,
    previous: Option<Positions>,
    clock: TickClock,
    gate: GateTimer,
    /// A state loaded mid-render: put the true positions back on the next step.
    restore_pending: bool,
    /// Switched off mid-render: only that render is followed to its end.
    detached: bool,
}

impl BatmanHighRefresh {
    pub fn new(slot: usize) -> Self {
        Self {
            slot,
            render: None,
            last_flip: None,
            last_page: 0,
            current: None,
            previous: None,
            clock: TickClock::default(),
            gate: GateTimer::default(),
            restore_pending: false,
            detached: false,
        }
    }

    /// Writes positions `fraction` of the way from the previous update's to
    /// `truth`. Words that jumped too far, or are new, stay as they are.
    fn draw_between(&self, bus: &mut GameView, truth: &Positions, fraction: f64) {
        let Some(previous) = &self.previous else {
            return;
        };
        for &(addr, now) in &truth.words {
            let Some(before) = previous.get(addr) else {
                continue;
            };
            if addr == STREAK {
                if let Some(drawn) = streak_between(before, now, fraction) {
                    write_word(bus, addr, drawn);
                }
                continue;
            }
            let step = i32::from(now.wrapping_sub(before) as i16);
            if step == 0 || step.abs() > MAX_STEP {
                continue;
            }
            let back = offset_back(step, fraction);
            write_word(bus, addr, now.wrapping_sub(back as u16));
        }
    }

    fn start_render(&mut self, ctx: &mut StepCtx, extra: bool) {
        let truth = Positions::read(&ctx.game);
        if extra {
            ctx.game.ram_mut()[UPDATE_FLAGS] |= UPDATE_BIT;
        }
        let call = DrawOnlyCall::begin(ctx, extra);
        // Positions that differ from the last update's were moved by game
        // code outside the update passes (camera corrections, the grappling
        // hook climb). That starts a new slide, like an update: otherwise the
        // next update would draw a position the extra renders had already
        // passed, a visible step back.
        let skipped_update = extra && self.current.as_ref().is_some_and(|c| *c != truth);
        if extra && !skipped_update {
            // Slide in game time, towards when the gate timer will open the
            // next update; the last update gap is the fallback.
            let fraction = self
                .gate
                .fraction(ctx.game.ram(), ctx.cycles)
                .or_else(|| self.clock.fraction(ctx.cycles, MAX_PERIOD))
                .unwrap_or(1.0);
            self.draw_between(&mut ctx.game, &truth, fraction);
        } else {
            // A new update: shift the history and draw where the last one was.
            self.gate.slide_start = if skipped_update {
                Some(ctx.cycles)
            } else {
                self.gate.last_tick
            };
            self.clock.tick(ctx.cycles);
            self.previous = self.current.replace(truth.clone());
            if self.clock.smoothable(MAX_PERIOD) {
                self.draw_between(&mut ctx.game, &truth, 0.0);
            }
        }
        self.render = Some(Render { call, truth });
    }

    fn finish_render(&mut self, bus: &mut GameView, returned: bool) {
        let Some(render) = self.render.take() else {
            return;
        };
        if render.call.draw_only && returned {
            // Undo everything but the page state the extra render's flip set.
            let page_flags = bus.ram()[PAGE_FLAGS] & 0x01;
            let bios_page = bus.ram()[BIOS_PAGE];
            render.call.finish(bus, true);
            bus.ram_mut()[PAGE_FLAGS] = (bus.ram()[PAGE_FLAGS] & !0x01) | page_flags;
            bus.ram_mut()[BIOS_PAGE] = bios_page;
            bus.ram_mut()[UPDATE_FLAGS] &= !UPDATE_BIT;
        } else {
            render.call.finish(bus, returned);
        }
        for &(addr, value) in &render.truth.words {
            write_word(bus, addr, value);
        }
    }
}

impl Enhancement for BatmanHighRefresh {
    fn id(&self) -> &'static str {
        ID
    }

    fn uses_cpu_hooks(&self) -> bool {
        true
    }

    fn before_step(&mut self, ctx: &mut StepCtx) -> StepAction {
        if self.restore_pending {
            self.restore_pending = false;
            if let Some(render) = &self.render {
                for &(addr, value) in &render.truth.words {
                    write_word(&mut ctx.game, addr, value);
                }
            }
        }
        if self.render.is_none()
            && !self.detached
            && ctx.cpu.pc == RENDER_CALL
            && ctx.cpu.irq_depth == 0
            && !ctx.cpu.halted
            && cart_bank_mapped(&ctx.game, self.slot, RENDER_CALL, STATE_BANK)
        {
            if ctx.game.ram()[UPDATE_FLAGS] & UPDATE_BIT != 0 {
                self.start_render(ctx, false);
            } else if self.last_flip.is_some_and(|flip| ctx.frame > flip)
                && ctx.game.ram()[TICK_DIVIDER] > UPDATE_SOON
            {
                self.start_render(ctx, true);
            }
        }
        StepAction::Run
    }

    fn after_step(&mut self, ctx: &mut StepCtx, _info: &StepInfo) {
        self.gate.observe(ctx.game.ram()[TICK_DIVIDER], ctx.cycles);
        if let Some(render) = &self.render {
            if ctx.cpu.irq_depth == 0
                && ctx.cpu.pc == RENDER_RETURN
                && ctx.cpu.sp == render.call.entry_sp
            {
                self.finish_render(&mut ctx.game, true);
            } else if render.call.abandoned(ctx.frame, 4) {
                // Never returned (scene change or stack reset): keep its effects.
                self.finish_render(&mut ctx.game, false);
            }
        }
        let page = ctx.game.ram()[PAGE_FLAGS] & 0x01;
        if page != self.last_page {
            self.last_page = page;
            self.last_flip = Some(ctx.frame);
        }
    }

    fn overclock(&self) -> Option<u32> {
        Some(OVERCLOCK)
    }

    fn reset(&mut self) {
        *self = Self::new(self.slot);
    }

    /// The run history (last flip, page, update clock and the last two
    /// updates' positions) always, so that extra renders and smoothing resume
    /// exactly; and the render in progress, if any: the RAM then holds drawn
    /// (not true) positions, which loading puts back.
    fn save_state(&self) -> Option<(&'static str, Vec<u8>)> {
        let saved = Saved {
            last_flip: self.last_flip,
            last_page: self.last_page,
            clock: self.clock,
            gate: self.gate,
            current: self.current.clone(),
            previous: self.previous.clone(),
            render: self.render.clone(),
            legacy: false,
        };
        Some((STATE_TAG, saved.encode()))
    }

    fn state_tag(&self) -> Option<&'static str> {
        Some(STATE_TAG)
    }

    fn check_state(
        &self,
        sections: &[StateSection],
        frame: u64,
        cycles: u64,
    ) -> Result<(), String> {
        match sections.iter().find(|section| section.tag == STATE_TAG) {
            Some(section) => decode(&section.data, frame, cycles).map(|_| ()),
            None => Ok(()),
        }
    }

    fn load_state(&mut self, sections: &[StateSection], frame: u64, cycles: u64) {
        self.reset();
        let Some(saved) = sections
            .iter()
            .find(|section| section.tag == STATE_TAG)
            .and_then(|section| decode(&section.data, frame, cycles).ok())
        else {
            return;
        };
        self.last_flip = saved.last_flip;
        self.last_page = saved.last_page;
        self.clock = saved.clock;
        self.gate = saved.gate;
        self.current = saved.current;
        self.previous = saved.previous;
        // A resumed render puts the true positions back when it returns, as
        // in the uninterrupted run; an extra render's writes are undone from
        // the undo log the core saved with the state (version 14 on). From
        // older states the log is gone, so such a render keeps its writes.
        self.restore_pending = saved.legacy && saved.render.is_some();
        self.render = saved.render;
    }

    /// Any render: on return it puts the true positions back (and an extra
    /// render undoes its writes and clears the update flag).
    fn busy(&self) -> bool {
        self.render.is_some()
    }

    fn detach(&mut self) {
        self.detached = true;
    }

    fn reattach(&mut self) {
        self.detached = false;
    }

    fn resumes_draw_only(&self) -> bool {
        self.render
            .as_ref()
            .is_some_and(|render| render.call.draw_only)
    }
}

const STATE_TAG: &str = "batman-and-robin";
/// Version 1 held only a render in progress; version 2 adds the run history;
/// version 3 the gate timer.
const STATE_VERSION: u8 = 3;
/// Most position words one update can hold.
const MAX_WORDS: usize = FIXED_WORDS.len() + 1 + 2 * MAX_OBJECTS;

/// Everything [`BatmanHighRefresh`] keeps across a save state.
#[derive(Debug, Default)]
struct Saved {
    last_flip: Option<u64>,
    last_page: u8,
    clock: TickClock,
    gate: GateTimer,
    current: Option<Positions>,
    previous: Option<Positions>,
    render: Option<Render>,
    /// A version 1 section: the render's start is a guess and RAM holds drawn
    /// positions, so the true ones are put back at once.
    legacy: bool,
}

impl Saved {
    /// Layout: version, render flag (byte 1, so tools can tell whether a
    /// render was in progress), page, last flip, tick, period, current and
    /// previous positions, the render if flagged, then (version 3) the gate
    /// timer: `$B4` flag and value, last interrupt, interrupt period, last
    /// tick and slide start.
    fn encode(&self) -> Vec<u8> {
        let mut data = vec![
            STATE_VERSION,
            u8::from(self.render.is_some()),
            self.last_page,
        ];
        put_option(&mut data, self.last_flip);
        put_option(&mut data, self.clock.tick_cycle);
        put_option(&mut data, self.clock.period);
        put_positions(&mut data, self.current.as_ref());
        put_positions(&mut data, self.previous.as_ref());
        match &self.render {
            None => {}
            Some(render) => {
                data.push(u8::from(render.call.draw_only));
                data.extend_from_slice(&render.call.entry_sp.to_be_bytes());
                data.extend_from_slice(&render.call.start_frame.to_be_bytes());
                data.extend_from_slice(&render.call.start_cycle.to_be_bytes());
                put_positions(&mut data, Some(&render.truth));
            }
        }
        let gate = &self.gate;
        data.push(u8::from(gate.last_count.is_some()));
        data.push(gate.last_count.unwrap_or(0));
        for value in [
            gate.last_irq,
            gate.irq_period,
            gate.last_tick,
            gate.slide_start,
        ] {
            put_option(&mut data, value);
        }
        data
    }
}

fn put_option(data: &mut Vec<u8>, value: Option<u64>) {
    data.push(u8::from(value.is_some()));
    data.extend_from_slice(&value.unwrap_or(0).to_be_bytes());
}

fn put_positions(data: &mut Vec<u8>, positions: Option<&Positions>) {
    let Some(positions) = positions else {
        data.push(0xFF);
        return;
    };
    data.push(positions.words.len() as u8);
    for &(addr, value) in &positions.words {
        data.extend_from_slice(&addr.to_be_bytes());
        data.extend_from_slice(&value.to_be_bytes());
    }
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

    /// Positions with `count` words already read.
    fn words(&mut self, count: u8) -> Option<Positions> {
        if usize::from(count) > MAX_WORDS {
            return None;
        }
        let words = (0..count)
            .map(|_| Some((self.u16()?, self.u16()?)))
            .collect::<Option<_>>()?;
        Some(Positions { words })
    }

    fn positions(&mut self) -> Option<Option<Positions>> {
        match self.u8()? {
            0xFF => Some(None),
            count => self.words(count).map(Some),
        }
    }
}

/// Parses a section of a state at `frame`/`cycles`.
fn decode(data: &[u8], frame: u64, cycles: u64) -> Result<Saved, String> {
    let bad = || "bad batman-and-robin section".to_string();
    let mut r = Reader(data);
    let saved = match r.u8() {
        Some(1) => decode_v1(&mut r, frame, cycles),
        Some(2) => decode_v2(&mut r),
        Some(STATE_VERSION) => decode_v2(&mut r).and_then(|saved| decode_gate(&mut r, saved)),
        _ => None,
    }
    .ok_or_else(bad)?;
    let render_ok = saved
        .render
        .as_ref()
        .is_none_or(|render| render.call.start_frame <= frame && render.call.start_cycle <= cycles);
    if !r.0.is_empty()
        || saved.last_flip.is_some_and(|flip| flip > frame)
        || saved.clock.tick_cycle.is_some_and(|tick| tick > cycles)
        || [
            saved.gate.last_irq,
            saved.gate.last_tick,
            saved.gate.slide_start,
        ]
        .iter()
        .any(|time| time.is_some_and(|time| time > cycles))
        || !render_ok
    {
        return Err(bad());
    }
    Ok(saved)
}

/// Version 1: a render in progress only, assumed to have started at load.
fn decode_v1(r: &mut Reader, frame: u64, cycles: u64) -> Option<Saved> {
    let extra = r.u8()? != 0;
    let entry_sp = r.u16()?;
    let count = r.u8()?;
    let truth = r.words(count)?;
    Some(Saved {
        render: Some(Render {
            call: DrawOnlyCall {
                entry_sp,
                start_frame: frame,
                start_cycle: cycles,
                draw_only: extra,
            },
            truth,
        }),
        legacy: true,
        ..Saved::default()
    })
}

/// The gate timer a version 3 section adds after the version 2 fields.
fn decode_gate(r: &mut Reader, saved: Saved) -> Option<Saved> {
    let has_count = r.flag()?;
    let count = r.u8()?;
    if !has_count && count != 0 {
        return None;
    }
    let gate = GateTimer {
        last_count: has_count.then_some(count),
        last_irq: r.option()?,
        irq_period: r.option()?,
        last_tick: r.option()?,
        slide_start: r.option()?,
    };
    // `observe` stores only periods in this range.
    if gate.irq_period.is_some_and(|p| !IRQ_PERIOD_RANGE.contains(&p)) {
        return None;
    }
    Some(Saved { gate, ..saved })
}

fn decode_v2(r: &mut Reader) -> Option<Saved> {
    let rendering = r.flag()?;
    let last_page = r.u8()?;
    let last_flip = r.option()?;
    let clock = TickClock {
        tick_cycle: r.option()?,
        period: r.option()?,
    };
    let current = r.positions()?;
    let previous = r.positions()?;
    let render = if rendering {
        let draw_only = r.flag()?;
        let entry_sp = r.u16()?;
        let start_frame = r.u64()?;
        let start_cycle = r.u64()?;
        let truth = r.positions()??;
        Some(Render {
            call: DrawOnlyCall {
                entry_sp,
                start_frame,
                start_cycle,
                draw_only,
            },
            truth,
        })
    } else {
        None
    };
    if last_page > 1 {
        return None;
    }
    Some(Saved {
        last_flip,
        last_page,
        clock,
        gate: GateTimer::default(),
        current,
        previous,
        render,
        legacy: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn positions(base: u16) -> Positions {
        Positions {
            words: FIXED_WORDS
                .iter()
                .map(|&addr| (addr, base + addr))
                .collect(),
        }
    }

    fn sample(render: bool) -> Saved {
        Saved {
            last_flip: Some(90),
            last_page: 1,
            clock: TickClock {
                tick_cycle: Some(1_000),
                period: Some(400),
            },
            gate: GateTimer {
                last_count: Some(4),
                last_irq: Some(1_500),
                irq_period: Some(23_800),
                last_tick: Some(900),
                slide_start: Some(900),
            },
            current: Some(positions(7)),
            previous: None,
            render: render.then(|| Render {
                call: DrawOnlyCall {
                    entry_sp: 0x01F0,
                    start_frame: 99,
                    start_cycle: 1_100,
                    draw_only: true,
                },
                truth: positions(3),
            }),
            legacy: false,
        }
    }

    fn same(a: &Saved, b: &Saved) -> bool {
        a.encode() == b.encode() && a.legacy == b.legacy
    }

    #[test]
    fn version_2_round_trips_with_and_without_a_render() {
        for render in [false, true] {
            let saved = sample(render);
            let data = saved.encode();
            assert_eq!(data[1], u8::from(render), "render flag is byte 1");
            let back = decode(&data, 100, 2_000).unwrap();
            assert!(same(&saved, &back));
        }
    }

    #[test]
    fn version_2_loads_without_a_gate_timer() {
        // A version 2 section is the version 3 one without the gate timer.
        let saved = sample(true);
        let mut data = saved.encode();
        data.truncate(data.len() - 2 - 4 * 9);
        data[0] = 2;
        let back = decode(&data, 100, 2_000).unwrap();
        assert_eq!(back.gate, GateTimer::default());
        assert_eq!(back.current, saved.current);
    }

    #[test]
    fn gate_timer_predicts_the_next_update() {
        let mut gate = GateTimer::default();
        // Interrupts every 10,000 cycles count $B4 down; a tick reloads it.
        for (count, cycle) in [
            (3, 0),
            (2, 10_000),
            (1, 20_000),
            (10, 30_000),
            (9, 40_000),
            (8, 50_000),
        ] {
            gate.observe(count, cycle);
        }
        assert_eq!(
            (gate.last_tick, gate.irq_period, gate.last_irq),
            (Some(30_000), Some(10_000), Some(50_000))
        );
        gate.slide_start = gate.last_tick;
        let mut ram = vec![0u8; 0x400];
        ram[GATE_SLOT] = 2;
        let entry = TIMER_TABLE + 3 * 2;
        ram[entry..entry + 3].copy_from_slice(&[1, 0, 1]);
        ram[TICK_DIVIDER] = 8;
        // The timer expires 8 interrupts after the last one, at 130,000.
        assert_eq!(gate.fraction(&ram, 50_000), Some(0.2));
        assert_eq!(gate.fraction(&ram, 80_000), Some(0.5));
        // A count of 2 adds a tick of 10 interrupts: expiry at 230,000.
        ram[entry + 2] = 2;
        assert_eq!(gate.fraction(&ram, 80_000), Some(0.25));
        // Expired: the update is due, so the slide is complete.
        ram[entry..entry + 3].copy_from_slice(&[0, 0, 0]);
        assert_eq!(gate.fraction(&ram, 80_000), Some(1.0));
    }

    #[test]
    fn version_1_is_a_render_started_at_load() {
        let mut data = vec![1, 1, 0x01, 0xF0, 1];
        data.extend_from_slice(&[0x00, 0xC4, 0x12, 0x34]);
        let saved = decode(&data, 50, 5_000).unwrap();
        assert!(saved.legacy);
        let render = saved.render.unwrap();
        assert!(render.call.draw_only);
        assert_eq!(
            (render.call.start_frame, render.call.start_cycle),
            (50, 5_000)
        );
        assert_eq!(render.truth.get(0xC4), Some(0x1234));
        assert_eq!(saved.last_flip, None);
    }

    #[test]
    fn rejects_bad_sections() {
        let good = sample(true).encode();
        assert!(decode(&good, 100, 2_000).is_ok());
        let mut cases = vec![
            good[..good.len() - 1].to_vec(),
            [good.as_slice(), &[0]].concat(),
        ];
        let mut version = good.clone();
        version[0] = 4;
        cases.push(version);
        let mut page = good.clone();
        page[2] = 2;
        cases.push(page);
        let mut flag = good.clone();
        flag[1] = 2;
        cases.push(flag);
        let mut many = sample(false).encode();
        many.truncate(3 + 27);
        many.push((MAX_WORDS + 1) as u8);
        cases.push(many);
        let mut period = sample(true);
        period.gate.irq_period = Some(u64::MAX);
        cases.push(period.encode());
        for (i, data) in cases.iter().enumerate() {
            assert!(decode(data, 100, 2_000).is_err(), "case {i}");
        }
        // Times after the state's own frame or cycle.
        assert!(decode(&good, 98, 2_000).is_err());
        assert!(decode(&good, 100, 1_050).is_err());
        assert!(decode(&sample(false).encode(), 89, 2_000).is_err());
    }

    #[test]
    fn streak_slides_only_while_shown() {
        // Shown at both updates, X 78 -> A0 (40 px): a quarter of the way.
        assert_eq!(streak_between(0x8078, 0x81A0, 0.25), Some(0x8182));
        assert_eq!(streak_between(0x8078, 0x81A0, 1.0), Some(0x81A0));
        // Leaving the screen (A0 -> C8) still slides.
        assert_eq!(streak_between(0x81A0, 0x82C8, 0.5), Some(0x82B4));
        // Just shown (stale X before), hidden, unmoved or too far: drawn as is.
        assert_eq!(streak_between(0x00C8, 0x80A0, 0.5), None);
        assert_eq!(streak_between(0x82C8, 0x02C8, 0.5), None);
        assert_eq!(streak_between(0x8078, 0x8178, 0.5), None);
        assert_eq!(streak_between(0x8010, 0x8050, 0.5), Some(0x8030));
        assert_eq!(streak_between(0x8010, 0x8051, 0.5), None);
    }
}
