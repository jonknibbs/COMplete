//! Hook points for optional, per-game enhancements.
//!
//! The core never names a game. A cartridge patch may name an enhancement id
//! ([`crate::patches::Patch::enhancement`]); when that cartridge is inserted,
//! [`crate::System`] asks its [`Registry`] to build it and then calls it at
//! fixed points. The registry may also name enhancements that are always
//! built (such as BIOS colour, which a host option switches on). The game
//! code itself lives outside the core (the `gc-enhance` crate, whose registry
//! a frontend passes to [`crate::System::with_registry`]).
//!
//! The CPU-step hooks see the machine through [`StepCtx`]: the CPU, and a
//! [`GameView`] of the bus that exposes only what enhancements need.
//!
//! Hooks, in the order they run:
//!
//! - CPU steps ([`Enhancement::before_step`], [`Enhancement::execute`],
//!   [`Enhancement::after_step`], [`Enhancement::before_dma`]) only for
//!   enhancements whose [`Enhancement::uses_cpu_hooks`] is true; with none
//!   active a step checks one flag.
//! - Once a vblank ([`Enhancement::at_vblank`]), with game RAM and the
//!   player's input: an [`InputMap`] ([`Enhancement::input_map`]) can hold
//!   buttons or hide the stylus from the game, leaving the player's own input
//!   untouched.
//! - Presentation ([`Enhancement::present`], [`Enhancement::finish`], then
//!   [`Enhancement::overlay`] after any colour pack).
//! - Settings read when the enhancement is built: CPU speed
//!   ([`Enhancement::overclock`]), audio mixing
//!   ([`Enhancement::mixes_dac_with_tones`]) and overlapping samples
//!   ([`Enhancement::overlaps_samples`]).
//! - Machine lifecycle ([`Enhancement::reset`]) and save states: each
//!   enhancement with state writes one tagged [`StateSection`], so adding one
//!   never changes the core state format.
//!
//! Accuracy stays the default: enhancements are display-only or opt-in, and
//! with [`Registry::NONE`] the list is empty.

use crate::bios::BiosInfo;
use crate::bus::{Bank, EXT_RAM_SIZE, GameComBus, InputMap, InputState, RAM_SIZE};
use crate::cpu::{Cpu, StepInfo};
use crate::crc32::crc32;
use crate::presentation::FrameOwner;
use crate::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

pub(crate) mod set;

pub const FRAMEBUFFER_SIZE: usize = SCREEN_WIDTH * SCREEN_HEIGHT;

/// One frame of pen indices (0-4), row-major.
pub type Framebuffer = [u8; FRAMEBUFFER_SIZE];

/// What the presentation hooks may look at.
pub struct PresentCtx<'a> {
    pub framebuffer: &'a Framebuffer,
    pub bios: BiosInfo,
    /// Which code drew the frame.
    pub owner: FrameOwner,
    /// The host's BIOS colour option.
    pub bios_colour: bool,
    /// The last frame the BIOS drew.
    pub last_bios_frame: &'a Framebuffer,
    /// Cartridge-owned frames since the cartridge was launched.
    pub frames_since_launch: u32,
}

/// The machine as the CPU-step hooks see it.
pub struct StepCtx<'a> {
    pub cpu: &'a mut Cpu,
    pub game: GameView<'a>,
    /// Machine-clock cycles and vblanks so far (before this step's cycles).
    pub cycles: u64,
    pub frame: u64,
}

impl<'a> StepCtx<'a> {
    pub(crate) fn new(cpu: &'a mut Cpu, bus: &'a mut GameComBus, cycles: u64, frame: u64) -> Self {
        StepCtx {
            cpu,
            game: GameView { bus },
            cycles,
            frame,
        }
    }
}

/// What an enhancement may see and change of the bus: general RAM, the
/// bank mapping, the undo log and a presentation-only blit shift. Writes
/// through it do not go through the CPU, so they skip the CPU's copy of the
/// register file (`00`-`0F`) and every probe.
pub struct GameView<'a> {
    bus: &'a mut GameComBus,
}

impl GameView<'_> {
    /// On-chip RAM `0000`-`03FF`, register area included.
    pub fn ram(&self) -> &[u8; RAM_SIZE] {
        &self.bus.ram
    }

    pub fn ram_mut(&mut self) -> &mut [u8; RAM_SIZE] {
        // The caller may write the sound registers.
        self.bus.audio.before_change(&self.bus.ram);
        &mut self.bus.ram
    }

    /// Extended RAM `E000`-`FFFF`.
    pub fn ext_ram(&self) -> &[u8; EXT_RAM_SIZE] {
        &self.bus.ext_ram
    }

    pub fn ext_ram_mut(&mut self) -> &mut [u8; EXT_RAM_SIZE] {
        &mut self.bus.ext_ram
    }

    /// What bank window `window` (0-3, for `2000`-`9FFF`) maps.
    pub fn bank(&self, window: usize) -> Bank {
        self.bus.banks[window]
    }

    /// Starts recording general-RAM writes (on-chip `0080`-`03FF` and
    /// extended RAM, interrupt handlers' writes excluded) so they can be
    /// undone with [`Self::undo_writes`].
    pub fn begin_undo(&mut self) {
        self.bus.begin_undo();
    }

    /// Stops recording and keeps every write made since [`Self::begin_undo`].
    pub fn discard_undo(&mut self) {
        self.bus.discard_undo();
    }

    /// Restores every recorded byte (the oldest value wins) and stops
    /// recording.
    pub fn undo_writes(&mut self) {
        self.bus.undo_writes();
    }

    /// Moves the next VRAM blit's destination by `(x, y)` pixels, clipped to
    /// the page. Presentation only; `None` cancels a pending shift.
    pub fn shift_next_blit(&mut self, shift: Option<(i32, i32)>) {
        self.bus.shift_next_blit(shift);
    }
}

/// What [`Enhancement::at_vblank`] sees.
pub struct VblankCtx<'a> {
    /// On-chip RAM `0000`-`03FF`.
    pub ram: &'a [u8; RAM_SIZE],
    /// The player's input, as the frontend set it (before any [`InputMap`]).
    pub input: &'a InputState,
    /// The image of the cart whose patch built this enhancement (with its
    /// ROM edits), for tables an enhancement reads from the game; `None` for
    /// an always-on enhancement or an empty slot.
    pub rom: Option<&'a [u8]>,
}

/// What [`Enhancement::before_step`] asks the CPU to do for this step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepAction {
    /// Execute the instruction normally.
    Run,
    /// Execute nothing: wait as if halted until an interrupt is taken.
    Wait,
    /// Take this opcode's timing and call [`Enhancement::execute`] instead of
    /// executing the instruction at PC (which the hook usually moves).
    Replace(u8),
}

/// A tagged block of enhancement state inside a save state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateSection {
    pub tag: String,
    /// Format version of the save state the section came from.
    pub state_version: u32,
    pub data: Vec<u8>,
}

/// Tag of the bytes that versions 7-11 stored after the machine fields,
/// before sections existed; the enhancement that wrote them parses them.
pub const LEGACY_TAG: &str = "legacy";

/// An optional behaviour attached to a cartridge through one of its patches.
pub trait Enhancement: Send {
    /// The id a patch names to request this enhancement.
    fn id(&self) -> &'static str;

    /// Whether the CPU-step hooks are used. Read when the enhancement is built.
    fn uses_cpu_hooks(&self) -> bool {
        false
    }

    /// Before each CPU step. Every CPU-hook enhancement runs; the first that
    /// returns something other than [`StepAction::Run`] decides the step.
    fn before_step(&mut self, _ctx: &mut StepCtx) -> StepAction {
        StepAction::Run
    }

    /// Runs in place of the instruction after a [`StepAction::Replace`].
    fn execute(&mut self, _ctx: &mut StepCtx) {}

    /// After each CPU step, before timers and vblank advance.
    fn after_step(&mut self, _ctx: &mut StepCtx, _info: &StepInfo) {}

    /// While the CPU is halted, just before a pending DMA transfer (DMC bit
    /// 7 set) runs.
    fn before_dma(&mut self, _ctx: &mut StepCtx) {}

    /// Once a vblank, after the frame is rendered: sees game RAM, the
    /// player's input and its cart's ROM to update the enhancement's state,
    /// such as what [`Self::input_map`] returns or [`Self::overlay`] draws.
    fn at_vblank(&mut self, _ctx: &VblankCtx) {}

    /// What this enhancement changes in the input the game reads, from its
    /// state alone (so a loaded state restores it exactly).
    fn input_map(&self) -> InputMap {
        InputMap::default()
    }

    /// CPU speed (percent of stock) this enhancement requires, overriding the
    /// host setting while it is active. Read when the enhancements are built,
    /// reset or loaded from a state, and after each [`Self::at_vblank`], so
    /// it may change between scenes. Keep the answer fixed between vblanks
    /// and in the save state, so that a loaded state resumes at the speed the
    /// uninterrupted run had.
    fn overclock(&self) -> Option<u32> {
        None
    }

    /// Hear the DAC whenever SGC bits 7 and 3 are set, mixed with the tone
    /// channels that are switched on, while this enhancement is active (as
    /// the host setting [`crate::audio::Audio::set_mix_dac_with_tones`]
    /// does). By default any tone channel bit silences the DAC, so games
    /// switch their music off to play a sample; a patch that leaves the music
    /// on asks for this. Read when the enhancement is built. It changes only
    /// the sound output (and the audio accumulator saved in states);
    /// emulation is unaffected.
    fn mixes_dac_with_tones(&self) -> bool {
        false
    }

    /// Drop masked timer requests during blits, as the hardware's
    /// one-request latch does (see [`crate::System::set_blit_irq_loss`]),
    /// while this enhancement is active. A patch whose game is paced by a
    /// fast timer, such as Fighters MegaMix's round timer, asks for this.
    /// Read when the enhancement is built. It changes emulation timing.
    fn blit_irq_loss(&self) -> bool {
        false
    }

    /// Let a sample the BIOS player cuts off finish under the next one, in
    /// the speaker signal, while this enhancement is active (as the host
    /// setting [`crate::audio::Audio::set_overlap_samples`] does). A patch
    /// that makes a game start sounds over busy ones asks for this. Read
    /// when the enhancement is built; emulation is unaffected.
    fn overlaps_samples(&self) -> bool {
        false
    }

    /// Power-on or reset: drop state that belonged to the old run.
    fn reset(&mut self) {}

    /// This enhancement's save-state section, if it has state to keep.
    fn save_state(&self) -> Option<(&'static str, Vec<u8>)> {
        None
    }

    /// The tag [`Self::save_state`] would use, without encoding the state.
    /// The core asks for it on every load to match sections to
    /// enhancements. The default calls `save_state`, which is always right;
    /// override it with the constant to skip the encoding. It must return
    /// the same tag as `save_state`.
    fn state_tag(&self) -> Option<&'static str> {
        self.save_state().map(|(tag, _)| tag)
    }

    /// Validates the sections of a state about to be loaded (`frame` and
    /// `cycles` are the state's). An error leaves the machine untouched.
    ///
    /// Contract: it rejects any section of its own that [`Self::load_state`]
    /// could not use (empty, truncated, corrupt or from an unknown version),
    /// so a state that loads always restores the enhancement exactly.
    fn check_state(
        &self,
        _sections: &[StateSection],
        _frame: u64,
        _cycles: u64,
    ) -> Result<(), String> {
        Ok(())
    }

    /// Restores from a state that [`Self::check_state`] accepted; without a
    /// section of its own the enhancement starts fresh.
    ///
    /// Contract: it never panics, whatever the sections hold. A section that
    /// `check_state` would reject is treated as missing (start fresh), never
    /// unwrapped or partly applied.
    fn load_state(&mut self, _sections: &[StateSection], _frame: u64, _cycles: u64) {}

    /// After [`Self::load_state`]: whether a draw-only call resumed from the
    /// state will undo its writes when it returns. The core then restores
    /// the bus's undo log saved with the state; otherwise it is dropped.
    fn resumes_draw_only(&self) -> bool {
        false
    }

    /// A call this enhancement follows (a render) is in progress and must run
    /// to its return or abandonment before the enhancement can be dropped
    /// without leaving game RAM changed.
    fn busy(&self) -> bool {
        false
    }

    /// The patch was switched off (or a state from a run that had it was
    /// loaded without it). Start nothing new; finish the call in progress as
    /// usual, which puts back what it changed. The core keeps a detached
    /// enhancement's step hooks running until [`Self::busy`] is false, then
    /// drops it. A detached enhancement's `before_step` must return
    /// [`StepAction::Run`] (debug builds check this); its state is saved
    /// under a separate `retiring:` section so a load can finish the call.
    fn detach(&mut self) {}

    /// The patch came back on before the detached call finished: carry on
    /// as before [`Self::detach`], with the same state (the bus's undo log
    /// belongs to this call, so no second instance is built).
    fn reattach(&mut self) {}

    /// Recolours a frame that no BIOS colour scene claimed. `rgba` holds the
    /// frame in the LCD palette (RGBA8). Returns `true` when the enhancement
    /// recognised and coloured the frame; later enhancements and colour packs
    /// then leave it alone.
    fn present(&self, _ctx: &PresentCtx, _rgba: &mut [u8]) -> bool {
        false
    }

    /// Runs for every enhancement after the `present` pass, whoever claimed
    /// the frame, and before any colour pack.
    fn finish(&self, _ctx: &PresentCtx, _rgba: &mut [u8]) {}

    /// Draws over the finished frame (`rgba`, RGBA8 at screen size), after
    /// any colour pack, for what is not part of the game's picture (a map or
    /// other heads-up display).
    fn overlay(&self, _ctx: &PresentCtx, _rgba: &mut [u8]) {}
}

/// One enhancement a system wants built.
pub struct Request<'a> {
    pub id: &'static str,
    /// Cartridge slot whose patch asked for it; `None` for always-on ids.
    pub slot: Option<usize>,
    /// Every id requested for this system, so an id can defer to another.
    pub requested: &'a [&'static str],
}

/// The enhancements a frontend makes available, passed to
/// [`crate::System::with_registry`].
#[derive(Clone, Copy)]
pub struct Registry {
    /// Builds the requested enhancement, or `None` for an unknown or
    /// superseded id.
    pub create: fn(&Request) -> Option<Box<dyn Enhancement>>,
    /// Ids built for every system, ahead of any a patch requests.
    pub always_on: &'static [&'static str],
    /// Every id `create` can build, so a state saved by an enhancement that
    /// is not active can still finish its render (see [`Enhancement::detach`]).
    /// Where two share a section tag, list the one that supersedes the other
    /// later: it is tried first for a section no active enhancement claims.
    pub ids: &'static [&'static str],
}

impl Registry {
    /// No enhancements: what [`crate::System::new`] uses.
    pub const NONE: Registry = Registry {
        create: |_| None,
        always_on: &[],
        ids: &[],
    };
}

/// A square framebuffer block at (x, y) and the CRC-32 of its pens.
pub type SignatureBlock = (usize, usize, u32);

/// CRC-32 of the `size` x `size` block whose top-left pixel is (x, y).
/// `size` is at most 16.
pub fn block_crc(framebuffer: &Framebuffer, x: usize, y: usize, size: usize) -> u32 {
    let mut buffer = [0; 16 * 16];
    let block = &mut buffer[..size * size];
    for row in 0..size {
        let source = (y + row) * SCREEN_WIDTH + x;
        block[row * size..(row + 1) * size].copy_from_slice(&framebuffer[source..source + size]);
    }
    crc32(block)
}

/// Whether at least `minimum_matches` of the `size`-pixel blocks in
/// `signature` match the frame.
pub fn signature_matches(
    framebuffer: &Framebuffer,
    signature: &[SignatureBlock],
    size: usize,
    minimum_matches: usize,
) -> bool {
    signature
        .iter()
        .filter(|&&(x, y, expected)| block_crc(framebuffer, x, y, size) == expected)
        .count()
        >= minimum_matches
}
