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
//! game, as in Sonic Jam's high refresh. The true values are put back as soon
//! as the renderer returns. See `docs/batman-and-robin-design.md`.

use gc_core::cpu::StepInfo;
use gc_core::enhance::{Enhancement, GameView, StateSection, StepAction, StepCtx};
use gc_core::bus::{Bank, BankSource};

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
/// Updates further apart than this (machine cycles, about 10 vblanks at
/// stock speed) are not smoothed.
const MAX_PERIOD: u64 = 930_000;

/// The positions one update left behind: (address, value) per word.
#[derive(Debug, Clone, Default)]
struct Positions {
    words: Vec<(u16, u16)>,
}

impl Positions {
    fn read(bus: &GameView) -> Self {
        let mut words: Vec<(u16, u16)> = FIXED_WORDS
            .iter()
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
    /// Stack pointer before the call.
    sp: u16,
    frame: u64,
    /// An extra render, whose RAM writes are undone.
    extra: bool,
    /// True positions to put back on return.
    truth: Positions,
}

pub struct BatmanHighRefresh {
    slot: usize,
    render: Option<Render>,
    /// Vblank of the most recent page flip, native or extra.
    last_flip: Option<u64>,
    last_page: u8,
    /// Positions at the last update and at the one before, with the cycle
    /// the last update's render started.
    current: Option<Positions>,
    previous: Option<Positions>,
    tick_cycle: Option<u64>,
    period: Option<u64>,
    /// A state loaded mid-render: put the true positions back on the next step.
    restore_pending: bool,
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
            tick_cycle: None,
            period: None,
            restore_pending: false,
        }
    }

    fn mapped(&self, ctx: &StepCtx, pc: u16, bank: u8) -> bool {
        if !(0x2000..0xA000).contains(&pc) {
            return false;
        }
        let window = usize::from((pc - 0x2000) >> 13);
        ctx.game.bank(window)
            == (Bank {
                source: BankSource::Cart(self.slot),
                offset: u32::from(bank) << 13,
            })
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
            let step = i32::from(now.wrapping_sub(before) as i16);
            if step == 0 || step.abs() > MAX_STEP {
                continue;
            }
            let back = (f64::from(step) * (1.0 - fraction)).round() as i32;
            write_word(bus, addr, now.wrapping_sub(back as u16));
        }
    }

    fn start_render(&mut self, ctx: &mut StepCtx, extra: bool) {
        let truth = Positions::read(&ctx.game);
        if extra {
            ctx.game.ram_mut()[UPDATE_FLAGS] |= UPDATE_BIT;
            ctx.game.begin_undo();
            let fraction = match (self.tick_cycle, self.period) {
                (Some(tick), Some(period)) if period > 0 && period <= MAX_PERIOD => {
                    (ctx.cycles.saturating_sub(tick) as f64 / period as f64).min(1.0)
                }
                _ => 1.0,
            };
            self.draw_between(&mut ctx.game, &truth, fraction);
        } else {
            // A new update: shift the history and draw where the last one was.
            self.period = self.tick_cycle.map(|tick| ctx.cycles.saturating_sub(tick));
            self.tick_cycle = Some(ctx.cycles);
            self.previous = self.current.replace(truth.clone());
            if self.period.is_some_and(|period| period <= MAX_PERIOD) {
                self.draw_between(&mut ctx.game, &truth, 0.0);
            }
        }
        self.render = Some(Render {
            sp: ctx.cpu.sp,
            frame: ctx.frame,
            extra,
            truth,
        });
    }

    fn finish_render(&mut self, bus: &mut GameView, returned: bool) {
        let Some(render) = self.render.take() else {
            return;
        };
        if render.extra {
            if returned {
                let page_flags = bus.ram()[PAGE_FLAGS] & 0x01;
                let bios_page = bus.ram()[BIOS_PAGE];
                bus.undo_writes();
                bus.ram_mut()[PAGE_FLAGS] = (bus.ram()[PAGE_FLAGS] & !0x01) | page_flags;
                bus.ram_mut()[BIOS_PAGE] = bios_page;
                bus.ram_mut()[UPDATE_FLAGS] &= !UPDATE_BIT;
            } else {
                bus.discard_undo();
            }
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
            && ctx.cpu.pc == RENDER_CALL
            && ctx.cpu.irq_depth == 0
            && !ctx.cpu.halted
            && self.mapped(ctx, RENDER_CALL, STATE_BANK)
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
        if let Some(render) = &self.render {
            if ctx.cpu.irq_depth == 0 && ctx.cpu.pc == RENDER_RETURN && ctx.cpu.sp == render.sp {
                self.finish_render(&mut ctx.game, true);
            } else if ctx.frame > render.frame + 4 {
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

    /// Only a state saved during a render has a section: the RAM then holds
    /// drawn (not true) positions, which loading puts back.
    fn save_state(&self) -> Option<(&'static str, Vec<u8>)> {
        let render = self.render.as_ref()?;
        let mut data = vec![STATE_VERSION, u8::from(render.extra)];
        data.extend_from_slice(&render.sp.to_be_bytes());
        data.push(render.truth.words.len() as u8);
        for &(addr, value) in &render.truth.words {
            data.extend_from_slice(&addr.to_be_bytes());
            data.extend_from_slice(&value.to_be_bytes());
        }
        Some((STATE_TAG, data))
    }

    fn check_state(&self, sections: &[StateSection], _: u64, _: u64) -> Result<(), String> {
        match sections.iter().find(|section| section.tag == STATE_TAG) {
            Some(section) => decode(&section.data).map(|_| ()),
            None => Ok(()),
        }
    }

    fn load_state(&mut self, sections: &[StateSection], frame: u64, _cycles: u64) {
        self.reset();
        let saved = sections
            .iter()
            .find(|section| section.tag == STATE_TAG)
            .and_then(|section| decode(&section.data).ok());
        if let Some((extra, sp, truth)) = saved {
            // The undo log is not saved: an extra render resumed here keeps
            // its writes, and on return only clears the update flag.
            self.render = Some(Render {
                sp,
                frame,
                extra,
                truth,
            });
            self.restore_pending = true;
        }
    }
}

const STATE_TAG: &str = "batman-and-robin";
const STATE_VERSION: u8 = 1;

fn decode(data: &[u8]) -> Result<(bool, u16, Positions), String> {
    let bad = || "bad batman-and-robin section".to_string();
    let [version, extra, sp_high, sp_low, count, rest @ ..] = data else {
        return Err(bad());
    };
    if *version != STATE_VERSION || rest.len() != usize::from(*count) * 4 {
        return Err(bad());
    }
    let words = rest
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[a, b, c, d]| (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d])))
        .collect();
    Ok((*extra != 0, u16::from_be_bytes([*sp_high, *sp_low]), Positions { words }))
}
