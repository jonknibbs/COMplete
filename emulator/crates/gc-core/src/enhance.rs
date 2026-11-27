//! Hook points for optional, per-game enhancements.
//!
//! The core never names a game. A cartridge patch may name an enhancement id
//! ([`crate::patches::Patch::enhancement`]); when that cartridge is inserted,
//! [`crate::System`] asks the installed [`Registry`] to build it and then
//! calls it at fixed points. The registry may also name enhancements that are
//! always built (such as BIOS colour, which a host option switches on). The
//! game code itself lives outside the core (the `gc-enhance` crate), which
//! installs its registry with [`set_registry`].
//!
//! Hooks, in the order they run:
//!
//! - CPU steps ([`Enhancement::before_step`], [`Enhancement::execute`],
//!   [`Enhancement::after_step`], [`Enhancement::before_dma`]) only for
//!   enhancements whose [`Enhancement::uses_cpu_hooks`] is true; with none
//!   active a step checks one flag.
//! - Presentation ([`Enhancement::present`], [`Enhancement::finish`]).
//! - Machine lifecycle ([`Enhancement::reset`]) and save states: each
//!   enhancement with state writes one tagged [`StateSection`], so adding one
//!   never changes the core state format.
//!
//! Accuracy stays the default: enhancements are display-only or opt-in, and
//! without a registry the list is empty.

use std::sync::OnceLock;

use crate::bios::BiosInfo;
use crate::cpu::{Cpu, StepInfo};
use crate::crc32::crc32;
use crate::memory::GameComBus;
use crate::presentation::FrameOwner;
use crate::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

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
    pub bios_color: bool,
    /// The last frame the BIOS drew.
    pub last_bios_frame: &'a Framebuffer,
    /// Cartridge-owned frames since the cartridge was launched.
    pub frames_since_launch: u32,
}

/// The machine as the CPU-step hooks see it.
pub struct StepCtx<'a> {
    pub cpu: &'a mut Cpu,
    pub bus: &'a mut GameComBus,
    /// Machine-clock cycles and vblanks so far (before this step's cycles).
    pub cycles: u64,
    pub frame: u64,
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
    fn execute(&mut self, _cpu: &mut Cpu, _bus: &mut GameComBus, _cycles: u64, _frame: u64) {}

    /// After each CPU step, before timers and vblank advance.
    fn after_step(&mut self, _ctx: &mut StepCtx, _info: &StepInfo) {}

    /// While the CPU is halted, just before a pending DMA transfer (DMC bit
    /// 7 set) runs.
    fn before_dma(&mut self, _ctx: &mut StepCtx) {}

    /// CPU speed (percent of stock) this enhancement requires, overriding the
    /// host setting while it is active.
    fn overclock(&self) -> Option<u32> {
        None
    }

    /// Power-on or reset: drop state that belonged to the old run.
    fn reset(&mut self) {}

    /// This enhancement's save-state section, if it has state to keep.
    fn save_state(&self) -> Option<(&'static str, Vec<u8>)> {
        None
    }

    /// Validates the sections of a state about to be loaded (`frame` and
    /// `cycles` are the state's). An error leaves the machine untouched.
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
    fn load_state(&mut self, _sections: &[StateSection], _frame: u64, _cycles: u64) {}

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
}

/// One enhancement a system wants built.
pub struct Request<'a> {
    pub id: &'static str,
    /// Cartridge slot whose patch asked for it; `None` for always-on ids.
    pub slot: Option<usize>,
    /// Every id requested for this system, so an id can defer to another.
    pub requested: &'a [&'static str],
}

/// The enhancements a frontend makes available.
pub struct Registry {
    /// Builds the requested enhancement, or `None` for an unknown or
    /// superseded id.
    pub create: fn(&Request) -> Option<Box<dyn Enhancement>>,
    /// Ids built for every system, ahead of any a patch requests.
    pub always_on: &'static [&'static str],
}

static REGISTRY: OnceLock<Registry> = OnceLock::new();

/// Installs the process-wide enhancement registry. Only the first call takes
/// effect; frontends call this once at startup, before creating a `System`.
pub fn set_registry(registry: Registry) {
    let _ = REGISTRY.set(registry);
}

pub(crate) fn create(request: &Request) -> Option<Box<dyn Enhancement>> {
    REGISTRY
        .get()
        .and_then(|registry| (registry.create)(request))
}

pub(crate) fn always_on() -> &'static [&'static str] {
    REGISTRY.get().map_or(&[], |registry| registry.always_on)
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
