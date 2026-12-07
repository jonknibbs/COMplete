//! Williams Arcade Classics high refresh (experimental, emulator-only).
//!
//! Defender, Defender II, Joust and Sinistar on this cartridge pace their main
//! loops with a BIOS software timer: each pass polls input, asks the kernel
//! whether the timer has expired, and only then runs one game update and one
//! render with a page flip (about 20 updates a second, 11.5 in Joust). Every
//! step is a whole number of pixels per update, so running the logic faster
//! would speed the game up. Instead, with the CPU overclocked, this keeps the
//! game's own updates and adds renders in between:
//!
//! - On a waiting pass ([`Spec::hook`]), once a vblank has gone by since the
//!   last flip, the enhancement saves the game's registers and jumps to the
//!   game's own render block ([`Spec::render`]), after any [`Spec::overlays`]
//!   whose condition holds (things the game draws from its logic). Calls
//!   that change game state (collisions, pickups, counters:
//!   [`Spec::skip_calls`]) are skipped. Every RAM write the blocks make is
//!   undone except the page flip's own ([`Spec::flip_call`]), so the kernel's
//!   page state stays in step with the LCD. Then the registers are put back
//!   and the pass carries on where it was.
//! - Native renders draw true positions (these renderers also run the
//!   games' collision checks); the positions ([`Spec::positions`]) are taken
//!   when each one ends, since some renderers move things themselves.
//!   Extra renders draw moving things carried on along their last step, by
//!   the share of the update period gone by ([`GateTimer`]). This adds no
//!   lag; something that stops or turns overshoots by less than one step for
//!   at most a vblank or two.
//! - Sinistar moves things only on every second update ([`Period`]): its own
//!   renders run but are not shown, and every frame shown is an extra render
//!   placed within the two-update motion, with actors' own motion drawn one
//!   motion late so it never overshoots.
//! - Passes that skip the gate (Defender's explosion, hyperspace and
//!   wave-clear sequences advance once per pass) are held until the time they
//!   would take at stock speed ([`Pace`]), so overclocking does not shorten
//!   them.
//!
//! See `docs/williams-arcade-classics-design.md`.

use gc_core::bus::RAM_SIZE;
use gc_core::cpu::{REGISTER_RAM_SIZE, StepInfo};
use gc_core::enhance::{Enhancement, GameView, StateSection, StepAction, StepCtx};
use gc_core::regs;

use crate::high_refresh::{
    DrawOnlyCall, GateTimer, TICK_DIVIDER, TICK_PERIOD_RANGE, TickClock, cart_bank_mapped,
};

/// Enhancement id of the Defender and Defender II patch (one engine).
pub const DEFENDER_ID: &str = "williams-arcade-classics/defender-high-refresh";
/// Enhancement id of the Joust patch.
pub const JOUST_ID: &str = "williams-arcade-classics/joust-high-refresh";
/// Enhancement id of the Sinistar patch.
pub const SINISTAR_ID: &str = "williams-arcade-classics/sinistar-high-refresh";

/// BIOS display-page byte (bit 0 toggled by every flip).
const BIOS_PAGE: usize = 0x94;
/// RAM the flip service writes: kept when an extra render's writes are
/// undone.
const PAGE_BYTES: [usize; 2] = [BIOS_PAGE, 0x0206];
/// Updates further apart than this (machine cycles, about 11 vblanks) are
/// not smoothed.
const MAX_PERIOD: u64 = 1_000_000;

/// One position the renderer reads: a byte or big-endian word of on-chip RAM
/// that wraps at `modulus` (0: at its natural size).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub addr: u16,
    pub wide: bool,
    pub modulus: u16,
    pub value: u16,
}

impl Item {
    pub fn byte(ram: &[u8], addr: u16) -> Self {
        Item {
            addr,
            wide: false,
            modulus: 0,
            value: u16::from(ram[usize::from(addr)]),
        }
    }

    pub fn word(ram: &[u8], addr: u16, modulus: u16) -> Self {
        let a = usize::from(addr);
        Item {
            addr,
            wide: true,
            modulus,
            value: u16::from_be_bytes([ram[a], ram[a + 1]]),
        }
    }

    fn span(&self) -> i32 {
        match (self.modulus, self.wide) {
            (0, false) => 0x100,
            (0, true) => 0x1_0000,
            (m, _) => i32::from(m),
        }
    }

    fn write(&self, ram: &mut [u8], value: u16) {
        let a = usize::from(self.addr);
        if self.wide {
            ram[a..a + 2].copy_from_slice(&value.to_be_bytes());
        } else {
            ram[a] = value as u8;
        }
    }

    /// The value `shift` on from this one, wrapping at the item's span.
    fn offset(&self, shift: f64) -> u16 {
        (i32::from(self.value) + shift.round() as i32).rem_euclid(self.span()) as u16
    }

    fn read(&self, ram: &[u8]) -> u16 {
        let a = usize::from(self.addr);
        if self.wide {
            u16::from_be_bytes([ram[a], ram[a + 1]])
        } else {
            u16::from(ram[a])
        }
    }
}

/// The value to draw for `now` at `fraction` of an update after it, moving
/// on by the step from `before`; `None` if it did not move or moved more than
/// `max_step` (a spawn, a respawn, a jump).
fn ahead(before: &Item, now: &Item, fraction: f64, max_step: i32) -> Option<u16> {
    let step = step(before, now);
    if step == 0 || step.abs() > max_step {
        return None;
    }
    Some(now.offset(f64::from(step) * fraction))
}

/// The signed step from `before` to `now`, wrapping at the item's span.
fn step(before: &Item, now: &Item) -> i32 {
    let span = now.span();
    let step = (i32::from(now.value) - i32::from(before.value)).rem_euclid(span);
    if step > span / 2 { step - span } else { step }
}

/// For a [`Period`] game: the value to draw for each item of `current` at
/// `phase` (0 to 1) of the motion after it. Background items carry on along
/// their last motion; actors' last motion is split into the scroll (the
/// commonest step of the background items on that axis), carried on, and
/// their own part, drawn one motion late. Items that did not move or jumped
/// further than `max_step` are left out.
fn period_values(
    period: &Period,
    previous: &[Item],
    current: &[Item],
    phase: f64,
    max_step: i32,
) -> Vec<(Item, u16)> {
    let steps: Vec<(Item, i32)> = current
        .iter()
        .filter_map(|now| {
            let before = previous
                .iter()
                .find(|item| item.addr == now.addr && item.wide == now.wide)?;
            let step = step(before, now);
            (step.abs() <= max_step).then_some((*now, step))
        })
        .collect();
    let scroll = |vertical: bool| {
        let mut counts: Vec<(i32, usize)> = Vec::new();
        for (item, step) in &steps {
            if (period.kind)(item.addr) == (false, vertical) {
                match counts.iter_mut().find(|(s, _)| s == step) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((*step, 1)),
                }
            }
        }
        counts
            .into_iter()
            .max_by_key(|&(step, n)| (n, -step.abs()))
            .map_or(0, |(step, _)| step)
    };
    let scroll = [scroll(false), scroll(true)];
    steps
        .into_iter()
        .filter_map(|(now, step)| {
            let (actor, vertical) = (period.kind)(now.addr);
            let scroll = f64::from(scroll[usize::from(vertical)]);
            let shift = if actor {
                scroll * phase - (f64::from(step) - scroll) * (1.0 - phase)
            } else {
                f64::from(step) * phase
            };
            (shift.round() != 0.0).then(|| (now, now.offset(shift)))
        })
        .collect()
}

/// A pass that ignores the update gate, to be paced at stock speed.
pub struct Pacing {
    /// The main loop's first instruction: a pass runs from here to here.
    pub loop_top: u16,
    /// Whether the pass starting now ignores the gate.
    pub ungated: fn(&[u8]) -> bool,
}

/// Game code run from `start` until it reaches `end` with the stack as it
/// was (a `call` instruction and the one after it, or a run of calls).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub start: u16,
    pub end: u16,
}

/// Drawing the game does from its logic, repeated in extra renders while
/// `when` holds.
pub struct Overlay {
    pub block: Block,
    pub when: fn(&[u8]) -> bool,
}

/// What the engine needs to know about one game.
pub struct Spec {
    pub id: &'static str,
    pub state_tag: &'static str,
    /// Cart bank mapped where `hook` and the blocks are.
    pub bank: u8,
    /// A waiting pass reaches this instruction while the update flag is clear.
    pub hook: u16,
    /// RAM byte and bit set on a pass that is a game update.
    pub update_flag: (usize, u8),
    /// Extra renders run with the update flag set (the HUD draws some things
    /// only on update passes); its writes are undone as usual.
    pub flag_extras: bool,
    /// The render block, entered at `start` on update passes.
    pub render: Block,
    /// Run before `render` in extra renders.
    pub overlays: &'static [Overlay],
    /// The render's call to the page flip.
    pub flip_call: u16,
    /// Call instructions (3 bytes) skipped during extra renders.
    pub skip_calls: &'static [u16],
    /// RAM byte holding the gate timer's slot number.
    pub gate_slot: usize,
    /// An extra render is skipped when the gate timer expires within this
    /// many kernel ticks (5 ms each), so it does not delay the update: about
    /// as long as a render takes at `overclock`.
    pub update_soon: u64,
    pub overclock: u32,
    /// Largest per-update step (px) that is smoothed.
    pub max_step: i32,
    pub positions: fn(&[u8], &mut Vec<Item>),
    /// For games that move things only on every second update.
    pub period: Option<Period>,
    pub pacing: Option<Pacing>,
}

/// A game that moves things only on every second update (Sinistar), so a
/// motion takes two updates. Its own render is not shown: it still runs (the
/// collision checks are in it), but its flip is skipped and an extra render
/// right after it is shown instead, so every frame on screen is drawn at its
/// place in the two-update motion. Background items carry on along their
/// last motion; actors (things with their own AI) show the scroll carried on
/// and their own part of the motion one motion late, so a change of course
/// never overshoots.
pub struct Period {
    /// Read as an update's render starts: whether that update moved things.
    pub moved: fn(&[u8]) -> bool,
    /// Whether the render's flip may be hidden now (the main loop goes on to
    /// a waiting pass after it, where the extra render starts).
    pub hide: fn(&[u8]) -> bool,
    /// Whether the item at this address is an actor, and whether it is a Y
    /// coordinate (else X).
    pub kind: fn(u16) -> (bool, bool),
}

impl Spec {
    /// The block for `stage`: an overlay, or the render block.
    fn block(&self, stage: u8) -> Block {
        self.overlays
            .get(usize::from(stage))
            .map_or(self.render, |overlay| overlay.block)
    }

    /// The first stage at or after `from` that `plan` runs.
    fn next_stage(&self, plan: u8, from: u8) -> u8 {
        let last = self.overlays.len() as u8;
        (from..last)
            .find(|&stage| plan & (1 << stage) != 0)
            .unwrap_or(last)
    }
}

/// Defender and Defender II: bank 81, main loop at `81:60FA`. The gate
/// (`81:6224`, timer handle `$034E`) sets `$D0` bit 0; `81:6155` loops back
/// when it is clear. The update renders at `81:61A4 call $6B63`; the render
/// flips at `6B8D` and then clears the back page.
pub static DEFENDER: Spec = Spec {
    id: DEFENDER_ID,
    state_tag: "williams-defender",
    bank: 0x81,
    hook: 0x6155,
    update_flag: (0xD0, 0x01),
    flag_extras: false,
    render: Block {
        start: 0x61A4,
        end: 0x61A7,
    },
    overlays: &[],
    flip_call: 0x6B8D,
    // 735B: enemy-vs-ship and laser collisions (6839); 776F: shot-vs-ship
    // (6977, starts sounds); 7829: humanoid collision (7844); 6B7B: pickup
    // test (777F); 6B90: flash counter (713F).
    skip_calls: &[0x735B, 0x776F, 0x7829, 0x6B7B, 0x6B90],
    gate_slot: 0x034E,
    update_soon: 2,
    overclock: 400,
    max_step: 12,
    positions: defender_positions,
    period: None,
    pacing: Some(Pacing {
        loop_top: 0x60FA,
        // Wave clear ($D0 bit 4), explosion ($FA bit 2), hyperspace ($FA bit
        // 4), the $D1 bit 1 sequence.
        ungated: |ram| {
            ram[0xD0] & 0x10 != 0 || ram[0xFA] & 0x14 != 0 || ram[0xD1] & 0x02 != 0
        },
    }),
};

/// Camera `$D4:$D5` (world X, wraps at `0x600`), ship `$FB`/`$FC`, and the
/// enemy shots (15 records of X, Y, active at `02BC`).
fn defender_positions(ram: &[u8], items: &mut Vec<Item>) {
    items.push(Item::word(ram, 0x00D4, 0x600));
    items.push(Item::byte(ram, 0x00FB));
    items.push(Item::byte(ram, 0x00FC));
    for record in (0x02BC..0x02E9).step_by(3) {
        if ram[record + 2] != 0 {
            items.push(Item::byte(ram, record as u16));
            items.push(Item::byte(ram, record as u16 + 1));
        }
    }
}

/// Joust: bank 82, gameplay state `82:642E`. The gate (`82:666E`, timer
/// handle `$D5`, two units: about 11.5 updates a second) sets `$D1` bit 0;
/// idle passes end at `82:64A4 jmp $6024`. The update renders at `647A`,
/// flips at `648F`, clears the new back page and draws the HUD (`723F`
/// draws the stage banner only on update passes); the block ends before the
/// score bookkeeping at `649E`. The player logic draws the `$EB` animation
/// (`7976 call $7A91`) while `$D2` bit 7 is set.
pub static JOUST: Spec = Spec {
    id: JOUST_ID,
    state_tag: "williams-joust",
    bank: 0x82,
    hook: 0x64A4,
    update_flag: (0xD1, 0x01),
    flag_extras: true,
    render: Block {
        start: 0x647A,
        end: 0x649E,
    },
    overlays: &[Overlay {
        block: Block {
            start: 0x7976,
            end: 0x7979,
        },
        when: |ram| ram[0xEB] != 0 && ram[0xD2] & 0x80 != 0,
    }],
    flip_call: 0x648F,
    skip_calls: &[],
    gate_slot: 0x00D5,
    update_soon: 2,
    overclock: 300,
    max_step: 8,
    positions: joust_positions,
    period: None,
    pacing: None,
};

/// Every live object record (7 bytes from `0220` to `02B9`, `FF` = empty):
/// X at +1, Y at +2. Players are the last two, `02AC` and `02B3`.
fn joust_positions(ram: &[u8], items: &mut Vec<Item>) {
    for record in (0x0220..0x02BA).step_by(7) {
        if ram[record] != 0xFF {
            items.push(Item::byte(ram, record as u16 + 1));
            items.push(Item::byte(ram, record as u16 + 2));
        }
    }
}

/// Sinistar: bank 84, main loop at `84:6170`. The gate (`84:7E35`, timer
/// handle `$0342`) sets `$D0` bit 0; `84:6190` loops back when it is clear.
/// The update clears the back page at `61A0` (before the logic), and renders
/// and flips at `61CD call $6DF1` (which draws only while `$D0` bit 0 is
/// set). Stars, scrolling and the AI move only on every second update, when
/// `$035D` bit 6 is set (the renderer adds `$40` to it at `7112`). After the
/// render, `61D0 jmp $7E63` goes back to the loop unless `$D2` bit 4 is set.
pub static SINISTAR: Spec = Spec {
    id: SINISTAR_ID,
    state_tag: "williams-sinistar",
    bank: 0x84,
    hook: 0x6190,
    update_flag: (0xD0, 0x01),
    flag_extras: true,
    render: Block {
        start: 0x61CD,
        end: 0x61D0,
    },
    overlays: &[Overlay {
        block: Block {
            start: 0x61A0,
            end: 0x61A3,
        },
        when: |_| true,
    }],
    flip_call: 0x6E0F,
    // 6F40: object collisions (6F52); 6E57: ship collisions (7063); 7471:
    // crystal pickup (74BE: score and a sound); 7474: crystals against
    // objects (74F1). Sounds started there could not be taken back.
    skip_calls: &[0x6F40, 0x6E57, 0x7471, 0x7474],
    gate_slot: 0x0342,
    update_soon: 1,
    overclock: 500,
    max_step: 16,
    positions: sinistar_positions,
    period: Some(Period {
        moved: |ram| ram[0x035D] & 0x40 != 0,
        hide: |ram| ram[0xD2] & 0x10 == 0,
        kind: sinistar_kind,
    }),
    pacing: None,
};

/// Stars (10 X,Y screen bytes at `0345`); objects (15 records of 6 bytes at
/// `0220`) and planetoids (20 at `027A`), live when the type nibble is set,
/// with X and Y words at +2 and +4; crystals (10 records of 5 bytes at
/// `0310`, live when the type is not 0, X and Y words at +1 and +3); and
/// Sinistar's position (`$0365`, `$0367`), which its pieces are drawn from.
fn sinistar_positions(ram: &[u8], items: &mut Vec<Item>) {
    for star in 0x0345u16..0x0359 {
        items.push(Item::byte(ram, star));
    }
    for record in (0x0220..0x027A).step_by(6).chain((0x027A..0x02F2).step_by(6)) {
        if ram[record] & 0xF0 != 0 {
            items.push(Item::word(ram, record as u16 + 2, 0));
            items.push(Item::word(ram, record as u16 + 4, 0));
        }
    }
    for record in (0x0310..0x0342).step_by(5) {
        if ram[record] != 0 {
            items.push(Item::word(ram, record as u16 + 1, 0));
            items.push(Item::word(ram, record as u16 + 3, 0));
        }
    }
    items.push(Item::word(ram, 0x0365, 0));
    items.push(Item::word(ram, 0x0367, 0));
}

/// Objects, crystals and Sinistar are actors; stars and planetoids (which
/// only scroll and drift) are background.
fn sinistar_kind(addr: u16) -> (bool, bool) {
    match addr {
        0x0345..=0x0358 => (false, (addr - 0x0345) % 2 == 1),
        0x0220..=0x0279 => (true, (addr - 0x0220) % 6 == 4),
        0x027A..=0x02F1 => (false, (addr - 0x027A) % 6 == 4),
        0x0310..=0x0341 => (true, (addr - 0x0310) % 5 == 3),
        _ => (true, addr == 0x0367),
    }
}

/// Holds passes that ignore the update gate to their stock-speed length.
///
/// A pass's stock length is its CPU work plus the interrupt time that work
/// would see at stock speed: with `q` the share of machine time interrupts
/// take (the same at any CPU speed, since they come in real time), a pass
/// of `W` work cycles lasts `W / (1 - q)` at stock. Halted time in the pass
/// is DMA, which overclocking shortens by the same factor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Pace {
    /// Machine cycle the current pass started, if it is being measured.
    start: Option<u64>,
    ungated: bool,
    work: u64,
    irq: u64,
    halted: u64,
    /// The last pass ended early: hold the CPU until this cycle.
    hold_until: Option<u64>,
}

/// A "pass" longer than this (machine cycles, about four vblanks) was not
/// one: the game left the main loop (a respawn, a menu), so it is not held.
const MAX_PASS: u64 = 370_000;

impl Pace {
    fn stock_end(&self, now: u64, overclock: u32) -> Option<u64> {
        let start = self.start?;
        let elapsed = now.saturating_sub(start).max(1);
        if elapsed > MAX_PASS {
            return None;
        }
        let share = (self.irq as f64 / elapsed as f64).min(0.8);
        let work = self.work as f64 + self.halted as f64 * f64::from(overclock) / 100.0;
        Some(start.saturating_add((work / (1.0 - share)) as u64))
    }
}

/// Registers of the game's bank, saved around an extra render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Registers {
    pub(crate) base: u8,
    pub(crate) file: [u8; 16],
    pub(crate) ps1: u8,
}

impl Registers {
    pub(crate) fn save(ctx: &StepCtx) -> Self {
        let base = ctx.cpu.ps0 & 0xF8;
        let mut file = [0; 16];
        file.copy_from_slice(&ctx.cpu.reg_ram[usize::from(base)..usize::from(base) + 16]);
        Registers {
            base,
            file,
            ps1: ctx.cpu.ps1,
        }
    }

    pub(crate) fn restore(&self, ctx: &mut StepCtx) {
        let base = usize::from(self.base);
        ctx.cpu.reg_ram[base..base + 16].copy_from_slice(&self.file);
        if ctx.cpu.ps0 & 0xF8 == self.base {
            ctx.game.ram_mut()[..16].copy_from_slice(&self.file);
        }
        ctx.cpu.ps1 = self.ps1;
        ctx.game.ram_mut()[usize::from(regs::PS1)] = self.ps1;
    }
}

/// Where an extra render is with respect to the page flip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Before the flip call: writes are recorded.
    Drawing,
    /// Inside the flip call (entered with this stack pointer): writes stay.
    Flipping(u16),
    /// After the flip: writes are recorded again.
    After,
}

/// What an extra render adds to a render block in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Extra {
    /// The registers to put back and the pass to resume.
    registers: Registers,
    resume: u16,
    /// Bit n: overlay n runs; bit 7: the update flag was set for it.
    plan: u8,
    /// The block running: an overlay index, or the overlay count for the
    /// render block.
    stage: u8,
    phase: Phase,
}

const FLAG_SET: u8 = 0x80;

/// A render in progress.
#[derive(Debug, Clone, PartialEq)]
struct Render {
    call: DrawOnlyCall,
    /// True positions, put back when the render ends.
    truth: Vec<Item>,
    /// Values written for drawing: (address, value).
    drawn: Vec<(u16, u16)>,
    extra: Option<Extra>,
}

pub struct WilliamsHighRefresh {
    spec: &'static Spec,
    slot: usize,
    render: Option<Render>,
    last_flip: Option<u64>,
    last_page: u8,
    /// Frame of the last extra render, so one is never started twice in a
    /// vblank.
    last_extra: Option<u64>,
    current: Option<Vec<Item>>,
    previous: Option<Vec<Item>>,
    /// [`Period`] games: the last update did not move things, so the motion
    /// is in its second half.
    after_still: bool,
    /// The native render in progress is for an update that moved things.
    native_moved: bool,
    clock: TickClock,
    gate: GateTimer,
    pace: Pace,
    /// The step being taken started inside an interrupt handler.
    step_in_irq: bool,
    detached: bool,
}

impl WilliamsHighRefresh {
    pub fn new(spec: &'static Spec, slot: usize) -> Self {
        assert!(spec.overlays.len() < 7, "a plan has room for 7 overlays");
        Self {
            spec,
            slot,
            render: None,
            last_flip: None,
            last_page: 0,
            last_extra: None,
            current: None,
            previous: None,
            after_still: false,
            native_moved: false,
            clock: TickClock::default(),
            gate: GateTimer::default(),
            pace: Pace::default(),
            step_in_irq: false,
            detached: false,
        }
    }

    fn read_positions(&self, ram: &[u8]) -> Vec<Item> {
        let mut items = Vec::new();
        (self.spec.positions)(ram, &mut items);
        items
    }

    /// Writes positions `fraction` of an update on from the current ones;
    /// returns what was written.
    fn draw_ahead(&self, ram: &mut [u8], fraction: f64) -> Vec<(u16, u16)> {
        let (Some(previous), Some(current)) = (&self.previous, &self.current) else {
            return Vec::new();
        };
        let mut drawn = Vec::new();
        if let Some(period) = &self.spec.period {
            let phase = (if self.after_still { 0.5 } else { 0.0 }) + fraction / 2.0;
            for (now, value) in period_values(period, previous, current, phase, self.spec.max_step)
            {
                // Only things still where the last moving update left them.
                if now.read(ram) == now.value {
                    now.write(ram, value);
                    drawn.push((now.addr, value));
                }
            }
            return drawn;
        }
        for now in current {
            let Some(before) = previous.iter().find(|item| item.addr == now.addr) else {
                continue;
            };
            if before.wide != now.wide {
                continue;
            }
            // Only things still where the last native render left them: a
            // sequence that bypasses the render block (Defender's explosion)
            // can move them without a new snapshot.
            if now.read(ram) != now.value {
                continue;
            }
            if let Some(value) = ahead(before, now, fraction, self.spec.max_step) {
                now.write(ram, value);
                drawn.push((now.addr, value));
            }
        }
        drawn
    }

    fn at(&self, ctx: &StepCtx, pc: u16) -> bool {
        ctx.cpu.pc == pc
            && ctx.cpu.irq_depth == 0
            && !ctx.cpu.halted
            && cart_bank_mapped(&ctx.game, self.slot, pc, self.spec.bank)
    }

    fn update_due(&self, ram: &[u8]) -> bool {
        let (addr, bit) = self.spec.update_flag;
        ram[addr] & bit != 0
    }

    fn start_native(&mut self, ctx: &mut StepCtx) {
        let truth = self.read_positions(ctx.game.ram());
        self.gate.slide_start = self.gate.last_tick;
        self.clock.tick(ctx.cycles);
        // Read before the render: Sinistar's renderer advances the phase.
        self.native_moved = self
            .spec
            .period
            .as_ref()
            .is_none_or(|period| (period.moved)(ctx.game.ram()));
        self.render = Some(Render {
            call: DrawOnlyCall::begin(ctx, false),
            truth,
            drawn: Vec::new(),
            extra: None,
        });
    }

    /// Takes the positions a native render left (renderers move some things
    /// themselves: Defender's enemy shots, Sinistar's planetoids): the new
    /// current ones, unless a [`Period`] game's update did not move things.
    fn snapshot(&mut self, ram: &[u8]) {
        if self.native_moved || self.current.is_none() {
            self.previous = self.current.replace(self.read_positions(ram));
            self.after_still = false;
        } else {
            self.after_still = true;
        }
    }

    fn start_extra(&mut self, ctx: &mut StepCtx) {
        let truth = self.read_positions(ctx.game.ram());
        let registers = Registers::save(ctx);
        let fraction = if self.clock.smoothable(MAX_PERIOD) {
            self.gate
                .fraction(ctx.game.ram(), ctx.cycles, self.spec.gate_slot, MAX_PERIOD)
                .or_else(|| self.clock.fraction(ctx.cycles, MAX_PERIOD))
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let ram = ctx.game.ram();
        let mut plan = self
            .spec
            .overlays
            .iter()
            .enumerate()
            .filter(|(_, overlay)| (overlay.when)(ram))
            .fold(0u8, |plan, (n, _)| plan | 1 << n);
        let drawn = self.draw_ahead(ctx.game.ram_mut(), fraction);
        if self.spec.flag_extras {
            let (addr, bit) = self.spec.update_flag;
            ctx.game.ram_mut()[addr] |= bit;
            plan |= FLAG_SET;
        }
        let resume = ctx.cpu.pc;
        let stage = self.spec.next_stage(plan, 0);
        ctx.cpu.pc = self.spec.block(stage).start;
        self.last_extra = Some(ctx.frame);
        self.render = Some(Render {
            call: DrawOnlyCall::begin(ctx, true),
            truth,
            drawn,
            extra: Some(Extra {
                registers,
                resume,
                plan,
                stage,
                phase: Phase::Drawing,
            }),
        });
    }

    /// Puts back true positions where RAM still holds what was drawn.
    fn restore_truth(ram: &mut [u8], render: &Render) {
        for item in &render.truth {
            let drawn = render.drawn.iter().find(|&&(addr, _)| addr == item.addr);
            if let Some(&(_, value)) = drawn
                && item.read(ram) == value
            {
                item.write(ram, item.value);
            }
        }
    }

    /// Undoes the writes recorded since the extra render started or since
    /// the flip, keeping the page bytes and the live stack (from `sp` up to
    /// the render's entry: return addresses of calls in progress, which the
    /// log also recorded), and puts back the true positions.
    fn undo(game: &mut GameView, render: &Render, sp: u16) {
        let kept = PAGE_BYTES.map(|addr| game.ram()[addr]);
        let live = usize::from(sp)..usize::from(render.call.entry_sp).min(RAM_SIZE);
        let stack = game.ram().get(live.clone()).map(<[u8]>::to_vec);
        game.undo_writes();
        let ram = game.ram_mut();
        if let Some(stack) = stack {
            ram[live].copy_from_slice(&stack);
        }
        for (addr, value) in PAGE_BYTES.into_iter().zip(kept) {
            ram[addr] = value;
        }
        for item in &render.truth {
            item.write(ram, item.value);
        }
    }

    fn finish(&mut self, ctx: &mut StepCtx, returned: bool) {
        let Some(render) = self.render.take() else {
            return;
        };
        let Some(extra) = &render.extra else {
            Self::restore_truth(ctx.game.ram_mut(), &render);
            if returned {
                self.snapshot(ctx.game.ram());
            }
            return;
        };
        let recording = !matches!(extra.phase, Phase::Flipping(_));
        if extra.plan & FLAG_SET != 0 {
            let (addr, bit) = self.spec.update_flag;
            ctx.game.ram_mut()[addr] &= !bit;
        }
        if !returned {
            // Never came back (scene change or stack reset): keep its
            // effects; the game has moved on.
            if recording {
                ctx.game.discard_undo();
            }
            Self::restore_truth(ctx.game.ram_mut(), &render);
            return;
        }
        if recording {
            Self::undo(&mut ctx.game, &render, ctx.cpu.sp);
        }
        extra.registers.restore(ctx);
        ctx.cpu.pc = extra.resume;
    }

    /// Before each step of an extra render: skip the calls that change game
    /// state, stop recording writes around the flip, and go on to the next
    /// block when one ends.
    fn steer_extra(&mut self, ctx: &mut StepCtx) {
        let spec = self.spec;
        let has_current = self.current.is_some();
        let Some(render) = &mut self.render else {
            return;
        };
        if ctx.cpu.irq_depth != 0 || ctx.cpu.halted {
            return;
        }
        let pc = ctx.cpu.pc;
        let Some(extra) = &mut render.extra else {
            // The game's own render: a Period game's flip is skipped, and the
            // extra render that follows it is shown instead.
            if pc == spec.flip_call
                && has_current
                && spec.period.as_ref().is_some_and(|p| (p.hide)(ctx.game.ram()))
            {
                ctx.cpu.pc = pc.wrapping_add(3);
            }
            return;
        };
        match extra.phase {
            Phase::Drawing if pc == spec.flip_call => {
                let sp = ctx.cpu.sp;
                Self::undo(&mut ctx.game, render, sp);
                if let Some(extra) = &mut render.extra {
                    extra.phase = Phase::Flipping(sp);
                }
                return;
            }
            Phase::Flipping(sp)
                if pc == spec.flip_call.wrapping_add(3) && ctx.cpu.sp == sp =>
            {
                ctx.game.begin_undo();
                extra.phase = Phase::After;
                return;
            }
            _ => {}
        }
        if spec.skip_calls.contains(&pc) {
            ctx.cpu.pc = pc.wrapping_add(3);
            return;
        }
        let last = spec.overlays.len() as u8;
        if extra.stage < last
            && pc == spec.block(extra.stage).end
            && ctx.cpu.sp == render.call.entry_sp
        {
            extra.stage = spec.next_stage(extra.plan, extra.stage + 1);
            ctx.cpu.pc = spec.block(extra.stage).start;
        }
    }

    /// At the top of the main loop: hold a pass that ignored the gate to its
    /// stock length, then start measuring the next.
    fn pace(&mut self, ctx: &StepCtx) -> StepAction {
        let Some(pacing) = &self.spec.pacing else {
            return StepAction::Run;
        };
        if !self.at(ctx, pacing.loop_top) {
            return StepAction::Run;
        }
        if self.pace.hold_until.is_none() && self.pace.ungated {
            self.pace.hold_until = self.pace.stock_end(ctx.cycles, self.spec.overclock);
        }
        if self.pace.hold_until.is_some_and(|until| ctx.cycles < until) {
            return StepAction::Wait;
        }
        self.pace = Pace {
            start: Some(ctx.cycles),
            ungated: (pacing.ungated)(ctx.game.ram()),
            ..Pace::default()
        };
        StepAction::Run
    }
}

impl Enhancement for WilliamsHighRefresh {
    fn id(&self) -> &'static str {
        self.spec.id
    }

    fn uses_cpu_hooks(&self) -> bool {
        true
    }

    fn before_step(&mut self, ctx: &mut StepCtx) -> StepAction {
        self.step_in_irq = ctx.cpu.irq_depth > 0;
        if self.render.is_some() {
            self.steer_extra(ctx);
            return StepAction::Run;
        }
        if self.detached {
            return StepAction::Run;
        }
        if self.at(ctx, self.spec.render.start) && self.update_due(ctx.game.ram()) {
            self.start_native(ctx);
            return StepAction::Run;
        }
        if self.at(ctx, self.spec.hook)
            && !self.update_due(ctx.game.ram())
            && self.current.is_some()
            && self.last_flip.is_some_and(|flip| ctx.frame > flip)
            && self.last_extra.is_none_or(|frame| ctx.frame > frame)
            && GateTimer::remaining(ctx.game.ram(), self.spec.gate_slot)
                .is_some_and(|ticks| ticks > self.spec.update_soon)
        {
            self.start_extra(ctx);
            return StepAction::Run;
        }
        self.pace(ctx)
    }

    fn after_step(&mut self, ctx: &mut StepCtx, info: &StepInfo) {
        self.gate.observe(ctx.game.ram()[TICK_DIVIDER], ctx.cycles);
        if self.pace.start.is_some() && self.pace.hold_until.is_none() {
            let cycles = u64::from(info.cycles);
            if info.halted {
                self.pace.halted += cycles;
            } else if self.step_in_irq || info.took_interrupt.is_some() {
                self.pace.irq += cycles;
            } else {
                self.pace.work += cycles;
            }
        }
        if let Some(render) = &self.render {
            let in_render = render
                .extra
                .as_ref()
                .is_none_or(|extra| extra.stage == self.spec.overlays.len() as u8);
            if in_render
                && ctx.cpu.irq_depth == 0
                && ctx.cpu.pc == self.spec.render.end
                && ctx.cpu.sp == render.call.entry_sp
            {
                self.finish(ctx, true);
            } else if render.call.abandoned(ctx.frame, 4) {
                self.finish(ctx, false);
            }
        }
        let page = ctx.game.ram()[BIOS_PAGE] & 0x01;
        if page != self.last_page {
            self.last_page = page;
            self.last_flip = Some(ctx.frame);
        }
    }

    fn overclock(&self) -> Option<u32> {
        Some(self.spec.overclock)
    }

    fn reset(&mut self) {
        *self = Self::new(self.spec, self.slot);
    }

    fn save_state(&self) -> Option<(&'static str, Vec<u8>)> {
        Some((self.spec.state_tag, self.encode()))
    }

    fn state_tag(&self) -> Option<&'static str> {
        Some(self.spec.state_tag)
    }

    fn check_state(
        &self,
        sections: &[StateSection],
        frame: u64,
        cycles: u64,
    ) -> Result<(), String> {
        match sections.iter().find(|s| s.tag == self.spec.state_tag) {
            Some(section) => self.decode(&section.data, frame, cycles).map(|_| ()),
            None => Ok(()),
        }
    }

    fn load_state(&mut self, sections: &[StateSection], frame: u64, cycles: u64) {
        self.reset();
        if let Some(restored) = sections
            .iter()
            .find(|s| s.tag == self.spec.state_tag)
            .and_then(|s| self.decode(&s.data, frame, cycles).ok())
        {
            *self = restored;
        }
    }

    fn busy(&self) -> bool {
        self.render.is_some()
    }

    fn detach(&mut self) {
        self.detached = true;
    }

    fn reattach(&mut self) {
        self.detached = false;
    }

    /// The core keeps the bus's undo log while an extra render is recording.
    fn resumes_draw_only(&self) -> bool {
        self.render
            .as_ref()
            .and_then(|render| render.extra.as_ref())
            .is_some_and(|extra| !matches!(extra.phase, Phase::Flipping(_)))
    }
}

const STATE_VERSION: u8 = 2;
/// Most items a game lists (Sinistar: 80); counts are stored in a byte.
const MAX_ITEMS: usize = 128;

impl WilliamsHighRefresh {
    /// Layout: version, page, last flip, last extra, tick, period, the gate
    /// timer, the pace, current and previous positions, `after_still`,
    /// `native_moved`, then
    /// the render in progress if any.
    fn encode(&self) -> Vec<u8> {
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

    fn decode(&self, data: &[u8], frame: u64, cycles: u64) -> Result<Self, String> {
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

    fn decode_fields(&self, r: &mut Reader, cycles: u64) -> Option<Self> {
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
        restored.render = Some(Render {
            call: DrawOnlyCall {
                draw_only: extra.is_some(),
                ..call
            },
            truth,
            drawn,
            extra,
        });
        Some(restored)
    }
}

fn put_option(w: &mut Vec<u8>, value: Option<u64>) {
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

    fn items(&mut self) -> Option<Option<Vec<Item>>> {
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

    fn item(addr: u16, wide: bool, modulus: u16, value: u16) -> Item {
        Item {
            addr,
            wide,
            modulus,
            value,
        }
    }

    #[test]
    fn ahead_carries_on_and_wraps() {
        let a = item(0xFB, false, 0, 0x20);
        let b = item(0xFB, false, 0, 0x28);
        assert_eq!(ahead(&a, &b, 0.0, 12), Some(0x28));
        assert_eq!(ahead(&a, &b, 0.5, 12), Some(0x2C));
        assert_eq!(ahead(&b, &a, 0.25, 12), Some(0x1E));
        // Too far, or unmoved: drawn where it is.
        assert_eq!(ahead(&a, &item(0xFB, false, 0, 0x40), 0.5, 12), None);
        assert_eq!(ahead(&a, &a, 0.5, 12), None);
        // The camera wraps at 0x600 in both directions.
        let c = item(0xD4, true, 0x600, 0x5FC);
        let d = item(0xD4, true, 0x600, 0x5FE);
        assert_eq!(ahead(&c, &d, 1.0, 12), Some(0x000));
        assert_eq!(ahead(&d, &c, 1.0, 12), Some(0x5FA));
        let e = item(0xD4, true, 0x600, 0x002);
        assert_eq!(ahead(&e, &d, 0.5, 12), Some(0x5FC));
    }

    #[test]
    fn pace_holds_to_stock_length() {
        // 4x: 100,000 work cycles took 25,000 machine cycles plus interrupts
        // taking a fifth of the time: 125,000 cycles at stock.
        let pace = Pace {
            start: Some(1_000),
            ungated: true,
            work: 100_000,
            irq: 6_250,
            halted: 0,
            hold_until: None,
        };
        assert_eq!(pace.stock_end(1_000 + 31_250, 400), Some(1_000 + 125_000));
        // Halted (DMA) time counts four times over.
        let dma = Pace {
            work: 0,
            irq: 0,
            halted: 1_000,
            ..pace
        };
        assert_eq!(dma.stock_end(2_000, 400), Some(5_000));
        // Not a pass: the game left the loop.
        assert_eq!(pace.stock_end(1_000 + MAX_PASS + 1, 400), None);
    }

    #[test]
    fn plans_run_chosen_overlays_then_the_render() {
        assert_eq!(JOUST.next_stage(0b1, 0), 0);
        assert_eq!(JOUST.next_stage(FLAG_SET, 0), 1);
        assert_eq!(JOUST.next_stage(0b1, 1), 1);
        assert_eq!(JOUST.block(0), JOUST.overlays[0].block);
        assert_eq!(JOUST.block(1), JOUST.render);
    }

    #[test]
    fn period_actors_lag_their_own_motion_and_carry_the_scroll() {
        let period = SINISTAR.period.as_ref().unwrap();
        // Two stars scrolled -6 in X; object 0220 moved -6 + its own -4.
        let previous = [
            item(0x345, false, 0, 50),
            item(0x347, false, 0, 90),
            item(0x222, true, 0, 0x300),
        ];
        let current = [
            item(0x345, false, 0, 44),
            item(0x347, false, 0, 84),
            item(0x222, true, 0, 0x300 - 10),
        ];
        let at = |phase| period_values(period, &previous, &current, phase, 16);
        // Just after the move: the stars as they are; the object back by its
        // own step (-4), i.e. where it was plus the scroll.
        assert_eq!(at(0.0), vec![(current[2], 0x300 - 6)]);
        // Half way: stars -3 on, the object -3 on from there, its own step
        // half drawn.
        assert_eq!(
            at(0.5),
            vec![(current[0], 41), (current[1], 81), (current[2], 0x300 - 11)]
        );
        // Just before the next move: the stars a whole scroll on, the object
        // where the next move (if it scrolls the same) will put it, less its
        // new own step.
        assert_eq!(
            at(1.0),
            vec![(current[0], 38), (current[1], 78), (current[2], 0x300 - 16)]
        );
    }

    #[test]
    fn state_with_impossible_pace_is_rejected() {
        let mut hr = WilliamsHighRefresh::new(&DEFENDER, 0);
        hr.pace.start = Some(400);
        hr.pace.work = u64::MAX;
        assert!(hr.decode(&hr.encode(), 20, 1_000).is_err());
        hr.pace.work = 77;
        hr.pace.hold_until = Some(u64::MAX);
        assert!(hr.decode(&hr.encode(), 20, 1_000).is_err());
        hr.pace.hold_until = Some(5_000);
        assert!(hr.decode(&hr.encode(), 20, 1_000).is_ok());
    }

    #[test]
    fn state_round_trips() {
        let mut hr = WilliamsHighRefresh::new(&JOUST, 0);
        hr.last_flip = Some(10);
        hr.last_page = 1;
        hr.clock.tick(500);
        hr.gate.last_count = Some(4);
        hr.gate.irq_period = Some(27_000);
        hr.pace.start = Some(400);
        hr.pace.work = 77;
        hr.current = Some(vec![
            item(0xD4, true, 0x600, 0x123),
            item(0xFB, false, 0, 9),
        ]);
        for phase in [Phase::Drawing, Phase::Flipping(0x3F5), Phase::After] {
            hr.render = Some(Render {
                call: DrawOnlyCall {
                    entry_sp: 0x3FB,
                    start_frame: 11,
                    start_cycle: 600,
                    draw_only: true,
                },
                truth: vec![item(0xFC, false, 0, 3)],
                drawn: vec![(0xFC, 4)],
                extra: Some(Extra {
                    registers: Registers {
                        base: 0x10,
                        file: [7; 16],
                        ps1: 0x40,
                    },
                    resume: 0x64A4,
                    plan: 0x81,
                    stage: 1,
                    phase,
                }),
            });
            let data = hr.encode();
            let back = hr.decode(&data, 20, 1_000).unwrap();
            assert_eq!(back.encode(), data);
            assert_eq!(back.render, hr.render);
            assert_eq!(
                back.resumes_draw_only(),
                !matches!(phase, Phase::Flipping(_))
            );
            assert!(hr.decode(&data, 10, 1_000).is_err(), "render after the state");
            assert!(hr.decode(&data[..data.len() - 1], 20, 1_000).is_err());
            assert!(hr.decode(&[data.as_slice(), &[0]].concat(), 20, 1_000).is_err());
        }
        // A native render has no extra.
        if let Some(render) = &mut hr.render {
            render.extra = None;
            render.call.draw_only = false;
        }
        let data = hr.encode();
        assert_eq!(hr.decode(&data, 20, 1_000).unwrap().render, hr.render);
    }
}
