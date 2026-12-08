//! Save states: snapshots of the whole emulated machine at an instruction boundary.
//!
//! A state records the CPU, RAM, VRAM, extended RAM, on-chip peripherals,
//! current emulated input, cycle/frame counters and the last completed
//! framebuffer. It never contains BIOS or cartridge ROM bytes; instead it
//! records their identity, and loading requires the same images in the same
//! slots. Debugger settings (breakpoints, write watches), the CPU overclock,
//! DMA timing, and BIOS auto-power-off setting are not part of a state and
//! are kept by [`System::load_state`]. Active enhancements with state (such
//! as Sonic Jam's physics) add tagged sections after the machine fields:
//! `u8` count, then per section a `u8`-length tag, a `u32` length and the
//! bytes. Unknown tags are ignored on load.
//!
//! File layout (little-endian):
//!
//! | offset | size | field |
//! |---|---|---|
//! | 0 | 8 | magic `GCSTATE\x1A` |
//! | 8 | 4 | format version |
//! | 12 | 4 | payload length |
//! | 16 | n | payload |
//! | 16 + n | 4 | CRC-32 of all preceding bytes |

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::cpu::{Cpu, REGISTER_RAM_SIZE};
use crate::crc32::crc32;
use crate::enhance::{LEGACY_TAG, StateSection};
use crate::bus::{
    Bank, BankSource, EXT_RAM_SIZE, GRID_COLUMNS, GRID_ROWS, InputState, RAM_SIZE, TIMER_LIMIT,
    Timer, VRAM_SIZE,
};
use crate::presentation::FrameOwner;
use crate::system::{CPU_HZ, LaunchState, PENS, REFRESH_UHZ, SCREEN_HEIGHT, SCREEN_WIDTH, System};

pub const MAGIC: [u8; 8] = *b"GCSTATE\x1A";
pub const VERSION: u32 = 15;
/// Oldest format version [`System::load_state`] still accepts. Version 2 lacks
/// the outstanding DMA transfer time and loads with none. In version 3 that
/// time delayed the DMA completion interrupt; such a state loads with the
/// interrupt raised and the time left as bus contention. Versions before 5
/// lack the interrupt nesting depth and load at main level. Versions before 6
/// lack the cartridge launch tracking used by BIOS colour; their frames count
/// as of unknown ownership until the main menu appears or the machine resets.
/// Version 7 adds the optional Sonic Jam fixed-point physics state and pacing
/// phase. Version 8 records which vertical speed the physics last wrote so
/// game-written launches take the arc back; version 9 adds substep velocity
/// remainders. Older states load those remainders as zero. Version 10 records
/// machine-time substeps, animation pacing, and movement fractions. Version 11
/// also preserves the current loop's native-rate logic tick. Version 12 moves
/// enhancement state into tagged sections (see [`StateSection`]); the Sonic
/// fields of versions 7-11 are handed to enhancements as a
/// [`LEGACY_TAG`] section. Version 13 adds the overclock's sub-cycle
/// remainder (with the overclock it belongs to); older states load it as zero.
/// Version 14 adds the RAM undo log of a draw-only render in progress and a
/// pending blit shift, so such a render resumes exactly; older states load
/// with neither. Version 15 adds the key-matrix select lines and the input
/// last latched into P0/P1; older states rebuild them from RAM and the
/// current input.
pub const MIN_VERSION: u32 = 2;
/// Most entries an undo log can hold: one per general-RAM address
/// (on-chip `0080`-`03FF` and extended RAM).
const MAX_UNDO_ENTRIES: usize = 0x380 + EXT_RAM_SIZE;
/// Largest blit shift a state may hold (pixels each way).
const MAX_BLIT_SHIFT: i32 = 256;
/// Upper bound on accepted state files; a version 12 state is about 58 KiB.
pub const MAX_STATE_SIZE: u64 = 256 * 1024;
/// Conventional file extension for state files.
pub const EXTENSION: &str = "gcs";

const HEADER_LEN: usize = 16;
const TRAILER_LEN: usize = 4;
const FRAMEBUFFER_LEN: usize = SCREEN_WIDTH * SCREEN_HEIGHT;
const BUTTON_MASK: u16 = (1 << 12) - 1;

/// Identity of a cartridge image: its file size and CRC-32.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CartId {
    pub file_size: u32,
    pub crc: u32,
}

impl fmt::Display for CartId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} KiB, CRC32 {:08X}", self.file_size / 1024, self.crc)
    }
}

/// The ROM images a state was created with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachineId {
    pub internal_crc: u32,
    pub kernel_crc: u32,
    /// Cartridge in each slot; `None` for an empty slot.
    pub carts: [Option<CartId>; 2],
}

/// Summary of a state file, available without a running machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateInfo {
    pub version: u32,
    pub machine: MachineId,
    pub frame: u64,
    pub cycles: u64,
    pub pc: u16,
    pub halted: bool,
}

#[derive(Debug)]
pub enum StateError {
    Io(io::Error),
    TooLarge(u64),
    NotAState,
    UnsupportedVersion(u32),
    Truncated,
    Corrupt,
    Invalid(String),
    BiosMismatch {
        state: (u32, u32),
        current: (u32, u32),
    },
    CartMismatch {
        slot: usize,
        state: Option<CartId>,
        current: Option<CartId>,
    },
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let cart = |c: &Option<CartId>| c.map_or("an empty slot".to_owned(), |c| c.to_string());
        match self {
            StateError::Io(e) => write!(f, "{e}"),
            StateError::TooLarge(n) => write!(
                f,
                "file is {n} bytes; save states are at most {MAX_STATE_SIZE} bytes"
            ),
            StateError::NotAState => write!(f, "not a Game.com save state"),
            StateError::UnsupportedVersion(v) => write!(
                f,
                "save state format version {v} is not supported (expected {MIN_VERSION} to {VERSION})"
            ),
            StateError::Truncated => write!(f, "save state is truncated"),
            StateError::Corrupt => write!(f, "save state is corrupt (checksum mismatch)"),
            StateError::Invalid(why) => write!(f, "save state is invalid: {why}"),
            StateError::BiosMismatch { state, current } => write!(
                f,
                "save state needs BIOS CRC32 {:08X}/{:08X}, but {:08X}/{:08X} is loaded",
                state.0, state.1, current.0, current.1
            ),
            StateError::CartMismatch {
                slot,
                state,
                current,
            } => write!(
                f,
                "save state needs {} in cartridge slot {slot}, but {} is loaded",
                cart(state),
                match current {
                    Some(c) => c.to_string(),
                    None => "nothing".to_owned(),
                }
            ),
        }
    }
}

impl std::error::Error for StateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StateError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for StateError {
    fn from(e: io::Error) -> Self {
        StateError::Io(e)
    }
}

mod parse;
use parse::parse;

fn invalid(why: impl Into<String>) -> StateError {
    StateError::Invalid(why.into())
}

/// Everything restored by a load, fully validated before being applied.
struct Snapshot {
    version: u32,
    audio: crate::audio::AudioState,
    machine: MachineId,
    cpu: Cpu,
    ram: [u8; RAM_SIZE],
    vram: Box<[u8; VRAM_SIZE]>,
    ext_ram: Box<[u8; EXT_RAM_SIZE]>,
    selected_cart: Option<usize>,
    banks: [Bank; 4],
    timers: [Timer; 2],
    input: InputState,
    irq_requests: u16,
    clock_timer_period: Option<u64>,
    clock_timer_count: u64,
    dma_busy: u32,
    cycles: u64,
    frame: u64,
    framebuffer: Box<[u8; FRAMEBUFFER_LEN]>,
    launch: LaunchState,
    frame_owner: FrameOwner,
    /// The overclock percentage in use at save time and its remainder.
    overclock: (u32, u32),
    /// A draw-only render's undo log (oldest value per address) and the
    /// pending blit shift.
    undo: Option<Vec<(u16, u8)>>,
    blit_shift: Option<(i32, i32)>,
    /// Key-matrix select lines and the input last latched into P0/P1.
    input_latch: Option<(u16, InputState)>,
    sections: Vec<StateSection>,
}

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn bool(&mut self, v: bool) {
        self.u8(v as u8);
    }
    fn input(&mut self, input: &InputState) {
        self.u16(input.buttons);
        self.bool(input.stylus.is_some());
        let (col, row) = input.stylus.unwrap_or((0, 0));
        self.u8(col);
        self.u8(row);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn bytes(&mut self, v: &[u8]) {
        self.0.extend_from_slice(v);
    }

    /// The BIOS and cartridge identities.
    fn machine_id(&mut self, id: &MachineId) {
        self.u32(id.internal_crc);
        self.u32(id.kernel_crc);
        for cart in id.carts {
            self.bool(cart.is_some());
            let cart = cart.unwrap_or(CartId {
                file_size: 0,
                crc: 0,
            });
            self.u32(cart.file_size);
            self.u32(cart.crc);
        }
    }

    /// The CPU registers.
    fn cpu(&mut self, cpu: &Cpu) {
        self.u16(cpu.pc);
        self.u16(cpu.sp);
        self.u8(cpu.sys);
        self.u8(cpu.ps0);
        self.u8(cpu.ps1);
        self.bytes(&cpu.reg_ram);
        self.u16(cpu.iflags);
        self.bool(cpu.halted);
        self.u16(cpu.last_pc);
        self.bool(cpu.mirror_base.is_some());
        self.u8(cpu.mirror_base.unwrap_or(0));
    }

    /// The enhancement sections: a count, then each tag and its bytes.
    fn sections(&mut self, sections: Vec<(String, Vec<u8>)>) {
        self.u8(sections.len() as u8);
        for (tag, data) in sections {
            self.u8(tag.len() as u8);
            self.bytes(tag.as_bytes());
            self.u32(data.len() as u32);
            self.bytes(&data);
        }
    }
}

/// CPU cycle of vblank `n` without overflow, or `None` if it does not fit in a `u64`.
fn checked_vblank_cycle(n: u64) -> Option<u64> {
    u64::try_from(n as u128 * CPU_HZ as u128 * 1_000_000 / REFRESH_UHZ as u128).ok()
}

impl System {
    /// Identity of the BIOS and cartridge images currently installed.
    pub fn machine_id(&self) -> MachineId {
        let info = self.machine.bus.bios.info();
        MachineId {
            internal_crc: info.internal_crc,
            kernel_crc: info.kernel_crc,
            carts: std::array::from_fn(|slot| {
                self.machine.bus.carts[slot].as_ref().map(|c| CartId {
                    file_size: c.file_size as u32,
                    crc: c.file_crc,
                })
            }),
        }
    }

    /// Serialises the whole machine. Call between [`System::step`]s.
    pub fn save_state(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(64 * 1024));
        w.bytes(&MAGIC);
        w.u32(VERSION);
        w.u32(0); // payload length, patched below

        w.machine_id(&self.machine_id());
        w.cpu(&self.machine.cpu);

        let bus = &self.machine.bus;
        w.bytes(&bus.ram);
        w.bytes(&bus.vram[..]);
        w.bytes(&bus.ext_ram[..]);
        w.u8(bus.selected_cart.map_or(0xFF, |s| s as u8));
        for bank in bus.banks {
            w.u8(match bank.source {
                BankSource::Kernel => 0,
                BankSource::Cart(slot) => 1 + slot as u8,
            });
            w.u32(bank.offset);
        }
        for t in bus.timers {
            w.bool(t.enabled);
            w.u32(t.prescale_max);
            w.u32(t.prescale_count);
            w.u8(t.upcounter_max);
        }
        w.input(&bus.input);
        w.u16(bus.irq_requests);
        w.bool(bus.clock_timer_period.is_some());
        w.u64(bus.clock_timer_period.unwrap_or(0));
        w.u64(bus.clock_timer_count);
        let audio = &bus.audio.state;
        for phase in audio.phase {
            w.u64(phase);
        }
        w.bytes(&audio.position);
        w.u16(audio.noise);
        w.u64(audio.sample_phase);
        w.bytes(&audio.integral.to_le_bytes());
        w.u32(bus.dma_busy);
        w.u8(self.machine.cpu.irq_depth);

        w.u64(self.machine.cycles);
        w.u64(self.machine.frame);
        w.bytes(&self.machine.framebuffer[..]);
        w.u8(launch_code(self.machine.launch));
        w.u8(owner_code(self.machine.frame_owner));
        w.u16(self.overclock() as u16);
        w.u16(self.overclock_remainder as u16);
        match bus.undo_snapshot() {
            None => w.u8(0),
            Some(log) => {
                w.u8(1);
                w.u16(log.len() as u16);
                for (addr, old) in log {
                    w.u16(addr);
                    w.u8(old);
                }
            }
        }
        match bus.dma_shift {
            None => w.u8(0),
            Some((x, y)) => {
                w.u8(1);
                w.u16(x as i16 as u16);
                w.u16(y as i16 as u16);
            }
        }
        w.u16(bus.input_mux);
        w.input(&bus.latched_input);
        w.sections(self.enhancements().sections());

        let mut out = w.0;
        let payload_len = (out.len() - HEADER_LEN) as u32;
        out[12..16].copy_from_slice(&payload_len.to_le_bytes());
        let crc = crc32(&out);
        out.extend_from_slice(&crc.to_le_bytes());
        out
    }

    /// Restores a state produced by [`System::save_state`].
    ///
    /// The state is fully validated, including the BIOS and cartridge
    /// identities, before anything changes; on error the machine is untouched.
    /// Breakpoints, write watches and `break_on_unknown` are kept; a pending
    /// write-watch hit is cleared.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        let snap = parse(data)?;
        check_machine(&snap.machine, &self.machine_id())?;
        let sections = self.enhancements().sections_for_active(&snap.sections);
        for enhancement in self.enhancements().active() {
            enhancement
                .check_state(&sections, snap.frame, snap.cycles)
                .map_err(invalid)?;
        }
        self.machine.cpu = snap.cpu;
        self.machine.cpu.irq_latch = self.machine.bus.irq_latch;
        self.profiler_lost_stack();
        let bus = &mut self.machine.bus;
        bus.ram = snap.ram;
        bus.vram = snap.vram;
        bus.ext_ram = snap.ext_ram;
        bus.selected_cart = snap.selected_cart;
        bus.banks = snap.banks;
        bus.timers = snap.timers;
        bus.uart.restore(&mut bus.ram);
        bus.input = snap.input;
        (bus.input_mux, bus.latched_input) = snap.input_latch.unwrap_or_else(|| {
            // Before version 15: assume the select lines in RAM and that P0/P1
            // match `input` (wrong while B, C or the stylus changed P1's low bits).
            let mux = bus.ram[crate::regs::P1 as usize] as u16
                | (bus.ram[crate::regs::P2 as usize] as u16) << 8;
            (mux, snap.input)
        });
        bus.irq_requests = snap.irq_requests;
        bus.clock_timer_period = snap.clock_timer_period;
        bus.clock_timer_count = snap.clock_timer_count;
        bus.dma_busy = snap.dma_busy;
        if bus.dma_cycles_per_kilopixel == 0 {
            // DMA timing is off here, so outstanding transfer time is dropped.
            bus.dma_busy = 0;
        }
        let _ = bus.probes.take_watch_hit();
        bus.audio.restore(
            snap.audio,
            bus.ram[crate::regs::SGC as usize],
            bus.ram[crate::regs::SGDA as usize],
        );
        self.machine.cycles = snap.cycles;
        self.machine.frame = snap.frame;
        self.machine.framebuffer = snap.framebuffer;
        self.display_hold = None;
        self.load_enhancement_states(&sections, snap.frame, snap.cycles);
        // The overclock is a host (or patch) setting and is kept. Its sub-cycle
        // remainder carries into the next step; it only means something at the
        // overclock it was saved with.
        // A draw-only render resumed by an enhancement undoes its writes on
        // return, as in the uninterrupted run; with none to resume (the
        // patch is off here), the log and shift are dropped.
        if self.enhancements().resumes_draw_only() {
            self.machine.bus.restore_undo(snap.undo);
            self.machine.bus.dma_shift = snap.blit_shift;
        }
        let (saved_overclock, remainder) = snap.overclock;
        self.overclock_remainder = if saved_overclock == self.overclock() {
            remainder
        } else {
            0
        };
        self.machine.launch = snap.launch;
        self.machine.frame_owner = snap.frame_owner;
        // The launch carry-over is not resumed.
        self.presenter.loaded_state();
        self.clear_graphics_trace(true);
        self.clear_provenance();
        Ok(())
    }
}

/// Checks that a state's images match the running machine.
pub fn check_machine(state: &MachineId, current: &MachineId) -> Result<(), StateError> {
    if (state.internal_crc, state.kernel_crc) != (current.internal_crc, current.kernel_crc) {
        return Err(StateError::BiosMismatch {
            state: (state.internal_crc, state.kernel_crc),
            current: (current.internal_crc, current.kernel_crc),
        });
    }
    for slot in 0..2 {
        if state.carts[slot] != current.carts[slot] {
            return Err(StateError::CartMismatch {
                slot,
                state: state.carts[slot],
                current: current.carts[slot],
            });
        }
    }
    Ok(())
}

/// Validates a state and returns its summary without loading it.
pub fn inspect(data: &[u8]) -> Result<StateInfo, StateError> {
    let snap = parse(data)?;
    Ok(StateInfo {
        version: snap.version,
        machine: snap.machine,
        frame: snap.frame,
        cycles: snap.cycles,
        pc: snap.cpu.pc,
        halted: snap.cpu.halted,
    })
}

fn launch_code(launch: LaunchState) -> u8 {
    match launch {
        LaunchState::Bios => 0,
        LaunchState::Launched => 1,
        LaunchState::Unknown => 2,
    }
}

fn owner_code(owner: FrameOwner) -> u8 {
    match owner {
        FrameOwner::Bios => 0,
        FrameOwner::Cartridge => 1,
        FrameOwner::Unknown => 2,
    }
}

/// Reads a state file, refusing anything larger than [`MAX_STATE_SIZE`].
pub fn read_file(path: &Path) -> Result<Vec<u8>, StateError> {
    crate::file::read_capped(path, MAX_STATE_SIZE).map_err(|e| match e {
        crate::file::ReadError::Io(e) => StateError::Io(e),
        crate::file::ReadError::TooLarge { len, .. } => StateError::TooLarge(len),
    })
}

/// Writes `data` through a temporary file in the same directory and renames
/// it into place, so a failed save never destroys an existing file.
pub fn write_file(path: &Path, data: &[u8]) -> io::Result<()> {
    static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);

    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("save state path has no file name"))?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let mut temp_name = name.to_os_string();
    temp_name.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed)
    ));
    let temp_path = match parent {
        Some(p) => p.join(temp_name),
        None => temp_name.into(),
    };
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)?;
    let result = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temp_path, path));
    if let Err(error) = result {
        if let Err(cleanup) = fs::remove_file(&temp_path)
            && cleanup.kind() != io::ErrorKind::NotFound
        {
            return Err(io::Error::other(format!(
                "{error}; could not remove temporary file {}: {cleanup}",
                temp_path.display()
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
