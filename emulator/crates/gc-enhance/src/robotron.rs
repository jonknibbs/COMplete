//! Robotron: 2084 (Williams Arcade Classics) 60 fps presentation
//! (experimental, emulator-only).
//!
//! Robotron moves everything on an 8 px grid: the player and shots a cell
//! per shot tick (about 14 and 20 a second), robots a cell every few to
//! sixty vblanks. It never flips pages: after any pass that changed
//! something, its renderer (`85:7189`) draws every sprite into a buffer and
//! copies the playfield to the LCD. This keeps the game's logic and grid and
//! smooths what is shown:
//!
//! - Every sprite is drawn through `85:717F` with its pixel position in
//!   `r8`/`r9` (cell × 8). Each draw is told apart by its caller (the return
//!   address) and how many times that caller has drawn in this render.
//!   When a sprite's position changes by one cell, it slides there from
//!   where it was shown over its own step interval (2 to 6 vblanks), so the
//!   player and shots move continuously and robots glide instead of jumping.
//!   The offset goes into `r8`/`r9` at `717F` and they are put back when it
//!   returns; the renderer is pure (collisions run separately on cells at
//!   `730A`), so the game's own renders are drawn the same way.
//! - Once a vblank while a sprite is sliding, an extra render runs at the
//!   end of a gameplay pass (`65FA`): the renderer up to the playfield copy
//!   (`71B6`), without the borders and HUD (which stay on the LCD). Its RAM
//!   writes are undone and the registers put back.
//! - The player steps only on passes that carry a shot tick (as the
//!   `robotron-timed-walk` ROM patch does, here at `85:654E`), so walking
//!   speed does not follow the CPU speed.
//!
//! - The HUD (`71F5`–`729F`, about 60% of a wave-1 render) is skipped when
//!   nothing it shows has changed since it was last drawn; it stays on the
//!   LCD. This part is also offered alone, as `robotron-hud-skip` ([`HUD_ID`]),
//!   with the timed walk (shorter passes would make the player faster).
//!
//! The slide adds up to one step interval of display lag (about 70 ms for
//! the player); the game itself is unchanged. See
//! `docs/williams-arcade-classics-design.md`.

use std::collections::HashMap;

use gc_core::bus::RAM_SIZE;
use gc_core::cpu::{REGISTER_RAM_SIZE, StepInfo};
use gc_core::enhance::{Enhancement, StateSection, StepAction, StepCtx};
use gc_core::regs;

use crate::high_refresh::{DrawOnlyCall, cart_bank_mapped};
use crate::williams::Registers;

/// Enhancement id of the Robotron patch.
pub const ID: &str = "williams-arcade-classics/robotron-high-refresh";
/// Enhancement id of the HUD skip on its own (superseded by [`ID`], which
/// includes it).
pub const HUD_ID: &str = "williams-arcade-classics/robotron-hud-skip";
const STATE_TAG: &str = "williams-robotron";
const HUD_STATE_TAG: &str = "williams-robotron-hud";

const BANK: u8 = 0x85;
/// The renderer's entry.
const RENDER: u16 = 0x7189;
/// Sprite draw: `r8`, `r9` = pixel X, Y.
const DRAW: u16 = 0x717F;
/// Just after the playfield copy (`71B3 call $4956`): an extra render ends.
const PLAYFIELD_SHOWN: u16 = 0x71B6;
/// End of a gameplay pass (`jmp $602C`): an extra render starts here.
const PASS_END: u16 = 0x65FA;
/// The player step (`bbc $D8,#5,$657F`): skipped unless a shot tick came.
const PLAYER_STEP: u16 = 0x654E;
/// Pass event flags: bit 0 shot tick, bit 5 move requested.
const EVENTS: usize = 0xD8;
/// The main loop's state dispatch (`jmp @$6037(r5)`, state in `$C4`).
const DISPATCH: u16 = 0x6033;
const GAME_STATE: usize = 0xC4;
/// Gameplay (`85:64C2`).
const PLAYING: u8 = 7;
/// The HUD block (after the borders), its two lives icons (whose frame is
/// `$D4` bit 0), and the renderer's `ret` that ends it.
const HUD: u16 = 0x71F5;
const HUD_ICONS: u16 = 0x725D;
const HUD_END: u16 = 0x729F;
/// The digit strings the HUD leaves (the game also uses them as scratch).
const HUD_TEXT: std::ops::Range<usize> = 0x0216..0x021D;
/// The HUD is drawn in full at least this often (vblanks), even unchanged, so
/// what a full draw gives the host comes back soon after a state load: a
/// colour pack's pixel tags, which a load clears.
const HUD_REFRESH: u64 = 30;
/// BIOS colours (`$9A`/`$9B`), set by the HUD's text.
const COLOURS: std::ops::Range<usize> = 0x9A..0x9C;

const CELL: i32 = 8;
/// Positions are kept in 1/16 px, intervals in 1/16 vblank.
const FIX: i32 = 16;
/// Step intervals (vblanks) a slide follows; a longer pause starts afresh.
const MIN_STEP: u64 = 2;
const MAX_STEP: u64 = 6;
/// Interval assumed before a sprite has stepped twice.
const FIRST_STEP: u64 = 4;
/// A sprite not drawn for this many vblanks is forgotten.
const FORGET: u64 = 60;
const OVERCLOCK: u32 = 400;
/// Most sprites tracked (the busiest waves draw well under this).
const MAX_TRACKS: usize = 255;

/// One sprite: the draw that shows it is `key` (caller, ordinal). It is
/// shown chasing the position the game draws it at, at a steady speed of a
/// cell per its (averaged) step interval and never more than a cell behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Track {
    key: (u16, u8),
    /// The position the game draws it at.
    raw: (u8, u8),
    /// Where it was shown at `updated` (1/16 px).
    pos: (i32, i32),
    updated: u64,
    /// Average step interval (1/16 vblank).
    interval: u32,
    last_move: Option<u64>,
    seen: u64,
}

fn fixed(raw: (u8, u8)) -> (i32, i32) {
    (i32::from(raw.0) * FIX, i32::from(raw.1) * FIX)
}

impl Track {
    fn new(key: (u16, u8), raw: (u8, u8), frame: u64) -> Self {
        Track {
            key,
            raw,
            pos: fixed(raw),
            updated: frame,
            interval: (FIRST_STEP as u32) * FIX as u32,
            last_move: None,
            seen: frame,
        }
    }

    /// Where it is shown at `frame` (1/16 px).
    fn shown_fixed(&self, frame: u64) -> (i32, i32) {
        // A little faster than a cell per interval, so it keeps up when the
        // game steps early instead of being pulled forward.
        let speed = (CELL * FIX * FIX * 9 / 8) as u64 / u64::from(self.interval.max(1));
        let travel = frame.saturating_sub(self.updated).saturating_mul(speed);
        let travel = i32::try_from(travel).unwrap_or(i32::MAX);
        let to = fixed(self.raw);
        let along = |from: i32, to: i32| from + (to - from).clamp(-travel, travel);
        (along(self.pos.0, to.0), along(self.pos.1, to.1))
    }

    /// Where it is shown at `frame`, in pixels.
    fn shown(&self, frame: u64) -> (i16, i16) {
        let (x, y) = self.shown_fixed(frame);
        let px = |v: i32| ((v + FIX / 2).div_euclid(FIX)) as i16;
        (px(x), px(y))
    }

    fn sliding(&self, frame: u64) -> bool {
        self.shown_fixed(frame) != fixed(self.raw)
    }

    /// The game now draws it at `raw`: a one-cell move is chased; anything
    /// else (a spawn, a respawn, a jump) is shown at once.
    fn observe(&mut self, raw: (u8, u8), frame: u64) {
        self.pos = self.shown_fixed(frame);
        self.updated = frame;
        self.seen = frame;
        if raw == self.raw {
            return;
        }
        let near = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() <= CELL;
        if !(near(raw.0, self.raw.0) && near(raw.1, self.raw.1)) {
            self.raw = raw;
            self.pos = fixed(raw);
            self.last_move = None;
            return;
        }
        if let Some(last) = self.last_move
            && let gap = frame - last
            && (MIN_STEP..=MAX_STEP).contains(&gap)
        {
            self.interval = (self.interval * 3 + gap as u32 * FIX as u32) / 4;
        }
        self.last_move = Some(frame);
        self.raw = raw;
        // Never more than a cell behind.
        let to = fixed(raw);
        let lag = CELL * FIX;
        self.pos = (
            self.pos.0.clamp(to.0 - lag, to.0 + lag),
            self.pos.1.clamp(to.1 - lag, to.1 + lag),
        );
    }
}

/// A draw in progress, until `717F` returns (the stack pointer rises above
/// `sp`): an interrupt taken at `717F` does not count it twice, and `r8`/`r9`
/// go back from `shown` to `raw` (each only if it still holds `shown`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pending {
    sp: u16,
    raw: (u8, u8),
    shown: (u8, u8),
}

/// What the HUD's text shows: lives (`$C6`, whose bit 6 also picks the
/// player, and `$037B`) and both scores (`0208`–`0215`).
type HudInputs = [u8; 16];

fn hud_inputs(ram: &[u8; RAM_SIZE]) -> HudInputs {
    let mut inputs = [0; 16];
    inputs[0] = ram[0xC6];
    inputs[1] = ram[0x037B];
    inputs[2..].copy_from_slice(&ram[0x0208..0x0216]);
    inputs
}

/// The HUD as last drawn, and a HUD draw in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Hud {
    /// Kept while every pass since was gameplay.
    drawn: Option<HudDrawn>,
    drawing: Option<HudDrawing>,
}

/// A HUD draw that ran in full.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HudDrawn {
    inputs: HudInputs,
    /// The digit strings it left.
    text: [u8; 7],
    /// The machine state the icons' draw depends on, when it reached them.
    registers: IconsEntry,
    /// Frame of the full draw.
    frame: u64,
}

/// A HUD draw in progress, entered at `sp` with `inputs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HudDrawing {
    sp: u16,
    inputs: HudInputs,
    registers: Option<IconsEntry>,
    /// Frame of the full draw it is (or repeats the icons of).
    frame: u64,
}

/// `r0`–`r7`, the BIOS colours and `PS1` as the HUD reaches its icons: what
/// the rest of the HUD leaves for the icons' draw (which sets `r8`–`r15`).
type IconsEntry = [u8; 11];

fn save_icons_entry(ctx: &StepCtx) -> IconsEntry {
    let mut entry = [0; 11];
    for (n, value) in entry[..8].iter_mut().enumerate() {
        *value = RobotronHighRefresh::register(ctx, n);
    }
    entry[8..10].copy_from_slice(&ctx.game.ram()[COLOURS]);
    entry[10] = ctx.cpu.ps1;
    entry
}

fn restore_icons_entry(ctx: &mut StepCtx, entry: &IconsEntry) {
    for (n, &value) in entry[..8].iter().enumerate() {
        RobotronHighRefresh::set_register(ctx, n, value);
    }
    ctx.game.ram_mut()[COLOURS].copy_from_slice(&entry[8..10]);
    ctx.cpu.ps1 = entry[10];
    ctx.game.ram_mut()[usize::from(regs::PS1)] = entry[10];
}

/// An extra render in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Extra {
    call: DrawOnlyCall,
    registers: Registers,
    resume: u16,
}

pub struct RobotronHighRefresh {
    slot: usize,
    /// The 60 fps presentation (and timed walk); without it, only the HUD
    /// skip.
    present: bool,
    hud: Hud,
    tracks: Vec<Track>,
    /// Draws so far in this render, by caller.
    ordinals: HashMap<u16, u8>,
    /// Frame of the last render (the game's or an extra).
    last_render: Option<u64>,
    pending: Option<Pending>,
    extra: Option<Extra>,
    detached: bool,
}

impl RobotronHighRefresh {
    pub fn new(slot: usize) -> Self {
        Self::with(slot, true)
    }

    /// The HUD skip alone.
    pub fn hud_only(slot: usize) -> Self {
        Self::with(slot, false)
    }

    fn with(slot: usize, present: bool) -> Self {
        Self {
            slot,
            present,
            hud: Hud::default(),
            tracks: Vec::new(),
            ordinals: HashMap::new(),
            last_render: None,
            pending: None,
            extra: None,
            detached: false,
        }
    }

    fn at(&self, ctx: &StepCtx, pc: u16) -> bool {
        ctx.cpu.pc == pc
            && ctx.cpu.irq_depth == 0
            && !ctx.cpu.halted
            && cart_bank_mapped(&ctx.game, self.slot, pc, BANK)
    }

    fn register(ctx: &StepCtx, n: usize) -> u8 {
        ctx.cpu.reg_ram[usize::from(ctx.cpu.ps0 & 0xF8) + n]
    }

    fn set_register(ctx: &mut StepCtx, n: usize, value: u8) {
        let base = usize::from(ctx.cpu.ps0 & 0xF8);
        ctx.cpu.reg_ram[base + n] = value;
        ctx.game.ram_mut()[n] = value;
    }

    /// At `717F`: tracks the sprite about to be drawn and moves it to where
    /// it is shown.
    fn draw(&mut self, ctx: &mut StepCtx) {
        if self.pending.is_some_and(|p| p.sp == ctx.cpu.sp) {
            return;
        }
        let sp = usize::from(ctx.cpu.sp);
        let ram = ctx.game.ram();
        let (Some(&hi), Some(&lo)) = (ram.get(sp), ram.get(sp + 1)) else {
            return;
        };
        let caller = u16::from_be_bytes([hi, lo]);
        let ordinal = self.ordinals.entry(caller).or_insert(0);
        let key = (caller, *ordinal);
        *ordinal = ordinal.saturating_add(1);
        let raw = (Self::register(ctx, 8), Self::register(ctx, 9));
        let frame = ctx.frame;
        let found = self.tracks.iter().position(|t| t.key == key);
        let shown = match found {
            Some(i) => {
                let track = &mut self.tracks[i];
                track.observe(raw, frame);
                track.shown(frame)
            }
            None if self.tracks.len() < MAX_TRACKS => {
                self.tracks.push(Track::new(key, raw, frame));
                (i16::from(raw.0), i16::from(raw.1))
            }
            None => return,
        };
        let shown = (shown.0 as u8, shown.1 as u8);
        self.pending = Some(Pending {
            sp: ctx.cpu.sp,
            raw,
            shown,
        });
        if shown != raw {
            Self::set_register(ctx, 8, shown.0);
            Self::set_register(ctx, 9, shown.1);
        }
    }

    /// The draw returned: `r8`/`r9` are put back.
    fn restore(ctx: &mut StepCtx, pending: Pending) {
        if Self::register(ctx, 8) == pending.shown.0 {
            Self::set_register(ctx, 8, pending.raw.0);
        }
        if Self::register(ctx, 9) == pending.shown.1 {
            Self::set_register(ctx, 9, pending.raw.1);
        }
    }

    /// A render (the game's or an extra) is entered.
    fn render_starts(&mut self, frame: u64) {
        self.ordinals.clear();
        self.last_render = Some(frame);
        self.tracks
            .retain(|t| frame.saturating_sub(t.seen) <= FORGET);
    }

    /// The HUD hooks: forgets the HUD when the game leaves gameplay, skips it
    /// when unchanged (unless detached), and records it when drawn.
    fn hud(&mut self, ctx: &mut StepCtx) {
        if self.at(ctx, DISPATCH) {
            if ctx.game.ram()[GAME_STATE] != PLAYING {
                self.hud = Hud::default();
            }
        } else if self.at(ctx, RENDER) {
            // A HUD draw that never returned.
            self.hud.drawing = None;
        } else if self.at(ctx, HUD) && self.extra.is_none() {
            let inputs = hud_inputs(ctx.game.ram());
            let sp = ctx.cpu.sp;
            match self.hud.drawn {
                Some(drawn)
                    if drawn.inputs == inputs
                        && ctx.frame < drawn.frame + HUD_REFRESH
                        && !self.detached =>
                {
                    // The text stands. The icons (cheap, animated) are drawn
                    // again from the state the full HUD reached them with,
                    // so RAM, registers and flags end as in full.
                    ctx.game.ram_mut()[HUD_TEXT].copy_from_slice(&drawn.text);
                    restore_icons_entry(ctx, &drawn.registers);
                    ctx.cpu.pc = HUD_ICONS;
                    self.hud.drawing = Some(HudDrawing {
                        sp,
                        inputs,
                        registers: Some(drawn.registers),
                        frame: drawn.frame,
                    });
                }
                _ => {
                    self.hud.drawn = None;
                    self.hud.drawing = Some(HudDrawing {
                        sp,
                        inputs,
                        registers: None,
                        frame: ctx.frame,
                    });
                }
            }
        } else if self.at(ctx, HUD_ICONS)
            && let Some(drawing) = &mut self.hud.drawing
            && drawing.sp == ctx.cpu.sp
            && drawing.registers.is_none()
        {
            drawing.registers = Some(save_icons_entry(ctx));
        } else if self.at(ctx, HUD_END)
            && let Some(drawing) = self.hud.drawing
            && drawing.sp == ctx.cpu.sp
            && let Some(registers) = drawing.registers
        {
            let mut text = [0; 7];
            text.copy_from_slice(&ctx.game.ram()[HUD_TEXT]);
            self.hud.drawn = Some(HudDrawn {
                inputs: drawing.inputs,
                text,
                registers,
                frame: drawing.frame,
            });
            self.hud.drawing = None;
        }
    }

    fn start_extra(&mut self, ctx: &mut StepCtx) {
        self.render_starts(ctx.frame);
        let registers = Registers::save(ctx);
        let call = DrawOnlyCall::begin(ctx, true);
        self.extra = Some(Extra {
            call,
            registers,
            resume: ctx.cpu.pc,
        });
        ctx.cpu.pc = RENDER;
    }

    fn finish_extra(&mut self, ctx: &mut StepCtx, returned: bool) {
        let Some(extra) = self.extra.take() else {
            return;
        };
        extra.call.finish(&mut ctx.game, returned);
        if returned {
            extra.registers.restore(ctx);
            ctx.cpu.pc = extra.resume;
        }
        // The registers (r8, r9 included) are the game's again.
        self.pending = None;
    }
}

impl Enhancement for RobotronHighRefresh {
    fn id(&self) -> &'static str {
        if self.present { ID } else { HUD_ID }
    }

    fn uses_cpu_hooks(&self) -> bool {
        true
    }

    fn before_step(&mut self, ctx: &mut StepCtx) -> StepAction {
        if ctx.cpu.irq_depth != 0 || ctx.cpu.halted {
            return StepAction::Run;
        }
        if let Some(pending) = self.pending
            && ctx.cpu.sp > pending.sp
        {
            Self::restore(ctx, pending);
            self.pending = None;
        }
        if let Some(extra) = &self.extra {
            if self.at(ctx, PLAYFIELD_SHOWN) && ctx.cpu.sp == extra.call.entry_sp {
                self.finish_extra(ctx, true);
                return StepAction::Run;
            }
            if extra.call.abandoned(ctx.frame, 4) {
                self.finish_extra(ctx, false);
            }
        }
        // Kept up to date while detached too (it never skips then), so a
        // patch switched back on finds it right.
        self.hud(ctx);
        if self.detached && self.extra.is_none() {
            return StepAction::Run;
        }
        // Both modes make passes shorter, which would make the player
        // faster: the player steps on shot ticks only (the timed walk).
        if !self.detached && self.at(ctx, PLAYER_STEP) {
            let events = ctx.game.ram()[EVENTS];
            if events & 0x20 != 0 && events & 0x01 == 0 {
                ctx.game.ram_mut()[EVENTS] = events & !0x20;
            }
        }
        if !self.present {
            return StepAction::Run;
        }
        if self.at(ctx, RENDER) {
            self.render_starts(ctx.frame);
        } else if self.at(ctx, DRAW) {
            self.draw(ctx);
        } else if self.detached {
        } else if self.at(ctx, PASS_END)
            && self.extra.is_none()
            && self.last_render.is_none_or(|frame| ctx.frame > frame)
            && self.tracks.iter().any(|t| t.sliding(ctx.frame))
        {
            self.start_extra(ctx);
        }
        StepAction::Run
    }

    fn after_step(&mut self, _ctx: &mut StepCtx, _info: &StepInfo) {}

    fn overclock(&self) -> Option<u32> {
        self.present.then_some(OVERCLOCK)
    }

    fn reset(&mut self) {
        *self = Self::with(self.slot, self.present);
    }

    fn save_state(&self) -> Option<(&'static str, Vec<u8>)> {
        Some((self.tag(), self.encode()))
    }

    fn state_tag(&self) -> Option<&'static str> {
        Some(self.tag())
    }

    fn check_state(
        &self,
        sections: &[StateSection],
        frame: u64,
        cycles: u64,
    ) -> Result<(), String> {
        match sections.iter().find(|s| s.tag == self.tag()) {
            Some(section) => self.decode(&section.data, frame, cycles).map(|_| ()),
            None => Ok(()),
        }
    }

    fn load_state(&mut self, sections: &[StateSection], frame: u64, cycles: u64) {
        self.reset();
        if let Some(restored) = sections
            .iter()
            .find(|s| s.tag == self.tag())
            .and_then(|s| self.decode(&s.data, frame, cycles).ok())
        {
            *self = restored;
        }
    }

    fn resumes_draw_only(&self) -> bool {
        self.extra.is_some()
    }

    fn busy(&self) -> bool {
        self.extra.is_some() || self.pending.is_some()
    }

    fn detach(&mut self) {
        self.detached = true;
    }

    fn reattach(&mut self) {
        self.detached = false;
    }
}

/// Version 2 added the HUD; version 1 (no HUD) still loads.
const STATE_VERSION: u8 = 2;

impl RobotronHighRefresh {
    fn tag(&self) -> &'static str {
        if self.present {
            STATE_TAG
        } else {
            HUD_STATE_TAG
        }
    }

    /// Layout: version, last render, ordinals, tracks, the pending draw, the
    /// extra render in progress if any, then the HUD.
    fn encode(&self) -> Vec<u8> {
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

    fn decode(&self, data: &[u8], frame: u64, cycles: u64) -> Result<Self, String> {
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
            if !times
                || !intervals.contains(&track.interval)
                || !near(pos.0, to.0)
                || !near(pos.1, to.1)
            {
                return None;
            }
            restored.tracks.push(track);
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
            restored.extra = Some(Extra {
                call,
                registers: Registers { base, file, ps1 },
                resume,
            });
        }
        if version >= 2 {
            if r.flag()? {
                restored.hud.drawn = Some(HudDrawn {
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
                restored.hud.drawing = Some(HudDrawing {
                    sp,
                    inputs,
                    registers,
                    frame: drawn_frame,
                });
            }
            if restored.hud.drawn.is_some_and(|drawn| drawn.frame > frame) {
                return None;
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walk_is_shown_at_a_steady_speed() {
        let mut t = Track::new((0x71A1, 0), (40, 40), 100);
        // Steps every 4 vblanks: 9/8 of 2 px a vblank, a step behind at most.
        t.observe((48, 40), 104);
        assert_eq!(t.shown(104), (40, 40));
        assert_eq!(t.shown(105), (42, 40));
        assert_eq!(t.shown(107), (47, 40));
        t.observe((56, 40), 108);
        assert_eq!(t.shown(108), (48, 40));
        assert_eq!(t.shown(110), (53, 40));
        // Steps every 3 vblanks: the speed moves toward 8/3 px a vblank.
        t.observe((64, 40), 111);
        assert_eq!(t.interval, (4 * 16 * 3 + 3 * 16) / 4);
        // (54 when the step came: pulled up to a cell behind.)
        assert_eq!(t.shown(111), (56, 40));
        assert_eq!(t.shown(112), (58, 40));
        // It stops: it reaches the cell and stays there.
        assert_eq!(t.shown(130), (64, 40));
        assert!(!t.sliding(130));
        // A step after a long pause keeps the walking speed.
        t.observe((64, 48), 200);
        assert_eq!(t.interval, (4 * 16 * 3 + 3 * 16) / 4);
        assert!(t.sliding(200));
    }

    #[test]
    fn it_is_never_more_than_a_cell_behind() {
        let mut t = Track::new((0x71A1, 0), (40, 40), 100);
        t.observe((48, 40), 101);
        t.observe((56, 40), 102);
        t.observe((64, 40), 103);
        assert_eq!(t.shown(103), (56, 40));
    }

    #[test]
    fn a_jump_is_shown_at_once() {
        let mut t = Track::new((0x6ED9, 2), (40, 40), 100);
        t.observe((120, 16), 101);
        assert_eq!(t.shown(101), (120, 16));
        assert!(!t.sliding(101));
    }

    impl RobotronHighRefresh {
        fn clone_state(&self) -> Self {
            self.decode(&self.encode(), u64::MAX, u64::MAX).unwrap()
        }
    }

    #[test]
    fn hud_state_round_trips_and_version_1_loads() {
        let mut hud = RobotronHighRefresh::hud_only(0);
        assert_eq!(hud.id(), HUD_ID);
        assert_eq!(hud.overclock(), None);
        hud.hud.drawn = Some(HudDrawn {
            inputs: [3; 16],
            text: [0x20, 0x20, 0x20, 0x20, 0x20, 0x30, 0],
            registers: [7; 11],
            frame: 90,
        });
        hud.hud.drawing = Some(HudDrawing {
            sp: 0x03F9,
            inputs: [4; 16],
            registers: None,
            frame: 95,
        });
        let data = hud.encode();
        let back = hud.decode(&data, 100, 1_000).unwrap();
        assert!(!back.present, "a HUD-only state loads as HUD-only");
        assert_eq!(back.hud, hud.hud);
        // Version 1 had no HUD: it loads with none.
        let plain = RobotronHighRefresh::new(0);
        let mut v1 = plain.encode();
        assert_eq!(v1.split_off(v1.len() - 2), [0, 0]);
        v1[0] = 1;
        let back = plain.decode(&v1, 100, 1_000).unwrap();
        assert_eq!(back.hud, Hud::default());
        assert!(
            hud.decode(&data, 92, 1_000).is_err(),
            "a draw after the state"
        );
        // The HUD skip alone refuses presentation state.
        let mut presenting = hud.clone_state();
        presenting.last_render = Some(50);
        assert!(hud.decode(&presenting.encode(), 100, 1_000).is_err());
        // A HUD draw whose return address is not in RAM.
        hud.hud.drawing.as_mut().unwrap().sp = 0xFFFF;
        assert!(hud.decode(&hud.encode(), 100, 1_000).is_err());
    }

    #[test]
    fn state_round_trips() {
        let mut hr = RobotronHighRefresh::new(0);
        hr.last_render = Some(90);
        hr.ordinals.insert(0x71A1, 1);
        let mut t = Track::new((0x71A1, 0), (40, 40), 80);
        t.observe((48, 40), 88);
        t.observe((56, 40), 91);
        hr.tracks.push(t);
        hr.pending = Some(Pending {
            sp: 0x0300,
            raw: (56, 40),
            shown: (51, 40),
        });
        let data = hr.encode();
        let back = hr.decode(&data, 100, 1_000).unwrap();
        assert_eq!(back.encode(), data);
        assert!(
            hr.decode(&data, 85, 1_000).is_err(),
            "times after the state"
        );
        // A position far off its cell (no overflow on extreme values).
        let mut far = hr.clone_state();
        far.tracks[0].pos.0 = i32::MIN;
        assert!(hr.decode(&far.encode(), 100, 1_000).is_err());
        // A pending draw whose return address is not in RAM.
        let mut far = hr.clone_state();
        far.pending.as_mut().unwrap().sp = 0xFFFF;
        assert!(hr.decode(&far.encode(), 100, 1_000).is_err());
    }
}
