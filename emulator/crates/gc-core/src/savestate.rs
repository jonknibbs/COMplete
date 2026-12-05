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
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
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
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], StateError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| invalid("payload is shorter than its contents"))?;
        let out = &self.data[self.pos..end];
        self.pos = end;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], StateError> {
        Ok(self.bytes(N)?.try_into().expect("length checked"))
    }
    fn input(&mut self) -> Result<InputState, StateError> {
        let buttons = self.u16()?;
        if buttons & !BUTTON_MASK != 0 {
            return Err(invalid(format!("button mask {buttons:04X} is invalid")));
        }
        let has_stylus = self.bool("stylus")?;
        let col = self.u8()?;
        let row = self.u8()?;
        if has_stylus && (col as usize >= GRID_COLUMNS || row as usize >= GRID_ROWS) {
            return Err(invalid(format!(
                "stylus cell ({col}, {row}) is off the grid"
            )));
        }
        Ok(InputState {
            buttons,
            stylus: has_stylus.then_some((col, row)),
        })
    }
    fn u8(&mut self) -> Result<u8, StateError> {
        Ok(self.bytes(1)?[0])
    }
    fn bool(&mut self, what: &str) -> Result<bool, StateError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            v => Err(invalid(format!("{what} flag has value {v}"))),
        }
    }
    fn u16(&mut self) -> Result<u16, StateError> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Result<u32, StateError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, StateError> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn boxed<const N: usize>(&mut self) -> Result<Box<[u8; N]>, StateError> {
        let mut b = Box::new([0u8; N]);
        b.copy_from_slice(self.bytes(N)?);
        Ok(b)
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

        let id = self.machine_id();
        w.u32(id.internal_crc);
        w.u32(id.kernel_crc);
        for cart in id.carts {
            w.bool(cart.is_some());
            let cart = cart.unwrap_or(CartId {
                file_size: 0,
                crc: 0,
            });
            w.u32(cart.file_size);
            w.u32(cart.crc);
        }

        let cpu = &self.machine.cpu;
        w.u16(cpu.pc);
        w.u16(cpu.sp);
        w.u8(cpu.sys);
        w.u8(cpu.ps0);
        w.u8(cpu.ps1);
        w.bytes(&cpu.reg_ram);
        w.u16(cpu.iflags);
        w.bool(cpu.halted);
        w.u16(cpu.last_pc);
        w.bool(cpu.mirror_base.is_some());
        w.u8(cpu.mirror_base.unwrap_or(0));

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
        let sections: Vec<_> = self
            .enhancements()
            .iter()
            .filter_map(|e| e.save_state())
            .collect();
        w.u8(sections.len() as u8);
        for (tag, data) in sections {
            w.u8(tag.len() as u8);
            w.bytes(tag.as_bytes());
            w.u32(data.len() as u32);
            w.bytes(&data);
        }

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
        for enhancement in self.enhancements() {
            enhancement
                .check_state(&snap.sections, snap.frame, snap.cycles)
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
        self.load_enhancement_states(&snap.sections, snap.frame, snap.cycles);
        // The overclock is a host (or patch) setting and is kept. Its sub-cycle
        // remainder carries into the next step; it only means something at the
        // overclock it was saved with.
        // A draw-only render resumed by an enhancement undoes its writes on
        // return, as in the uninterrupted run; with none to resume (the
        // patch is off here), the log and shift are dropped.
        if self.enhancements().iter().any(|e| e.resumes_draw_only()) {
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
        self.frames_since_launch = u32::MAX;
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

/// Checks the envelope (magic, version, length, checksum) and returns the
/// version and payload.
fn payload(data: &[u8]) -> Result<(u32, &[u8]), StateError> {
    if data.len() < MAGIC.len() {
        return Err(if MAGIC.starts_with(data) && !data.is_empty() {
            StateError::Truncated
        } else {
            StateError::NotAState
        });
    }
    if data[..MAGIC.len()] != MAGIC {
        return Err(StateError::NotAState);
    }
    if data.len() < HEADER_LEN {
        return Err(StateError::Truncated);
    }
    let version = u32::from_le_bytes(data[8..12].try_into().unwrap());
    if !(MIN_VERSION..=VERSION).contains(&version) {
        return Err(StateError::UnsupportedVersion(version));
    }
    let len = u32::from_le_bytes(data[12..16].try_into().unwrap()) as u64;
    let total = HEADER_LEN as u64 + len + TRAILER_LEN as u64;
    if total > MAX_STATE_SIZE {
        return Err(StateError::TooLarge(total));
    }
    let total = total as usize;
    if data.len() < total {
        return Err(StateError::Truncated);
    }
    if data.len() > total {
        return Err(invalid(format!(
            "{} unexpected bytes after the checksum",
            data.len() - total
        )));
    }
    let body = &data[..total - TRAILER_LEN];
    let stored = u32::from_le_bytes(data[total - TRAILER_LEN..].try_into().unwrap());
    if crc32(body) != stored {
        return Err(StateError::Corrupt);
    }
    Ok((version, &body[HEADER_LEN..]))
}

fn parse(data: &[u8]) -> Result<Snapshot, StateError> {
    let (version, data) = payload(data)?;
    let mut r = Reader { data, pos: 0 };

    let internal_crc = r.u32()?;
    let kernel_crc = r.u32()?;
    let mut carts = [None; 2];
    for (slot, cart) in carts.iter_mut().enumerate() {
        let present = r.bool("cartridge present")?;
        let id = CartId {
            file_size: r.u32()?,
            crc: r.u32()?,
        };
        if present {
            if !crate::cart::VALID_SIZES.contains(&(id.file_size as usize)) {
                return Err(invalid(format!(
                    "slot {slot} cartridge size {} is not a valid image size",
                    id.file_size
                )));
            }
            *cart = Some(id);
        }
    }
    let machine = MachineId {
        internal_crc,
        kernel_crc,
        carts,
    };

    let mut cpu = Cpu::new();
    cpu.pc = r.u16()?;
    cpu.sp = r.u16()?;
    cpu.sys = r.u8()?;
    cpu.ps0 = r.u8()?;
    cpu.ps1 = r.u8()?;
    cpu.reg_ram = r.array::<REGISTER_RAM_SIZE>()?;
    cpu.iflags = r.u16()?;
    if cpu.iflags >> 11 != 0 {
        return Err(invalid(format!(
            "pending interrupt mask {:04X} has undefined lines",
            cpu.iflags
        )));
    }
    cpu.halted = r.bool("halted")?;
    cpu.last_pc = r.u16()?;
    let has_mirror = r.bool("register mirror")?;
    let mirror = r.u8()?;
    if has_mirror && mirror & 7 != 0 {
        return Err(invalid(format!(
            "register bank base {mirror:02X} is unaligned"
        )));
    }
    cpu.mirror_base = has_mirror.then_some(mirror);

    let ram = r.array::<RAM_SIZE>()?;
    let vram = r.boxed::<VRAM_SIZE>()?;
    let ext_ram = r.boxed::<EXT_RAM_SIZE>()?;

    // Selections and banks may name an empty slot (a cart ejected without a
    // reset); the bus reads 0 from it, so such states are still valid.
    let selected_cart = match r.u8()? {
        0xFF => None,
        s @ 0..=1 => Some(s as usize),
        s => return Err(invalid(format!("cartridge selection {s} is out of range"))),
    };
    let mut banks = [Bank {
        source: BankSource::Kernel,
        offset: 0,
    }; 4];
    for (i, bank) in banks.iter_mut().enumerate() {
        let source = match r.u8()? {
            0 => BankSource::Kernel,
            s @ 1..=2 => BankSource::Cart(s as usize - 1),
            s => return Err(invalid(format!("MMU bank {i} source {s} is unknown"))),
        };
        let offset = r.u32()?;
        let limit = match source {
            BankSource::Kernel => 0x1F << 13,
            BankSource::Cart(_) => 0xFF << 13,
        };
        if offset & 0x1FFF != 0 || offset > limit {
            return Err(invalid(format!(
                "MMU bank {i} offset {offset:X} is invalid"
            )));
        }
        *bank = Bank { source, offset };
    }

    let mut timers = [Timer::default(); 2];
    for (i, t) in timers.iter_mut().enumerate() {
        t.enabled = r.bool("timer enabled")?;
        t.prescale_max = r.u32()?;
        t.prescale_count = r.u32()?;
        t.upcounter_max = r.u8()?;
        let control_reg = if i == 0 {
            crate::regs::TM0C
        } else {
            crate::regs::TM1C
        };
        let limit = TIMER_LIMIT[(ram[control_reg as usize] & 7) as usize];
        let current_max = limit * crate::bus::TIMER_UNITS_PER_PERIPHERAL_CYCLE;
        let valid = if t.prescale_max == 0 {
            !t.enabled && t.prescale_count == 0
        } else if t.prescale_max == current_max && t.prescale_count < current_max {
            true
        } else if [limit, limit * 2, limit / 2].contains(&t.prescale_max)
            && t.prescale_count < t.prescale_max
        {
            // Earlier states counted whole CPU cycles: selection 0 once took
            // two cycles, and selections 1-7 half their current periods.
            // Preserve fractional progress when converting to the fitted
            // peripheral clock.
            t.prescale_count =
                (t.prescale_count as u64 * current_max as u64 / t.prescale_max as u64) as u32;
            t.prescale_max = current_max;
            true
        } else {
            false
        };
        if !valid {
            return Err(invalid(format!("timer {i} prescaler state is invalid")));
        }
    }

    let input = r.input()?;

    let irq_requests = r.u16()?;
    if irq_requests >> 11 != 0 {
        return Err(invalid(format!(
            "interrupt request mask {irq_requests:04X} has undefined lines"
        )));
    }
    let has_clock = r.bool("clock timer")?;
    let period = r.u64()?;
    let clock_timer_count = r.u64()?;
    let clock_timer_period = has_clock.then_some(period);
    let max_period = 60 * CPU_HZ;
    let clock_valid = match clock_timer_period {
        Some(p) => (p == CPU_HZ || p == max_period) && clock_timer_count < p,
        None => clock_timer_count < max_period,
    };
    if !clock_valid {
        return Err(invalid("clock timer state is invalid"));
    }

    let audio = crate::audio::AudioState {
        phase: [r.u64()?, r.u64()?, r.u64()?],
        position: r.array()?,
        noise: r.u16()?,
        sample_phase: r.u64()?,
        integral: i64::from_le_bytes(r.array()?),
    };
    if audio.phase.iter().any(|&p| p >= crate::audio::MAX_PHASE)
        || audio.position.iter().any(|&p| p >= 32)
        || audio.noise == 0
        || audio.noise > 0x7fff
        || audio.sample_phase >= crate::audio::MASTER_HZ
        || audio.integral.unsigned_abs() > 744 * audio.sample_phase
    {
        return Err(invalid(
            "audio phase, noise sequence or sample accumulator is invalid",
        ));
    }

    let dma_busy = if version >= 3 { r.u32()? } else { 0 };
    if dma_busy > crate::bus::MAX_DMA_BUSY {
        return Err(invalid(format!(
            "DMA transfer time {dma_busy} exceeds the longest transfer"
        )));
    }
    // Version 3 held the completion interrupt back until the time had passed.
    let mut irq_requests = irq_requests;
    if version == 3 && dma_busy != 0 {
        irq_requests |= 1 << crate::cpu::Irq::Dma as u8;
    }
    cpu.irq_depth = if version >= 5 { r.u8()? } else { 0 };

    let cycles = r.u64()?;
    let frame = r.u64()?;
    let frame_ok = match (checked_vblank_cycle(frame), frame.checked_add(1)) {
        (Some(start), Some(next)) => {
            checked_vblank_cycle(next).is_some_and(|end| start <= cycles && cycles < end)
        }
        _ => false,
    };
    if !frame_ok {
        return Err(invalid(format!(
            "cycle count {cycles} does not belong to frame {frame}"
        )));
    }
    let framebuffer = r.boxed::<FRAMEBUFFER_LEN>()?;
    if framebuffer.iter().any(|&p| p as usize >= PENS.len()) {
        return Err(invalid("framebuffer contains an unknown pen"));
    }
    let (launch, frame_owner) = if version >= 6 {
        let launch = match r.u8()? {
            0 => LaunchState::Bios,
            1 => LaunchState::Launched,
            2 => LaunchState::Unknown,
            v => return Err(invalid(format!("cartridge launch state {v} is invalid"))),
        };
        let owner = match r.u8()? {
            0 => FrameOwner::Bios,
            1 => FrameOwner::Cartridge,
            2 => FrameOwner::Unknown,
            v => return Err(invalid(format!("frame owner {v} is invalid"))),
        };
        (launch, owner)
    } else {
        (LaunchState::Unknown, FrameOwner::Unknown)
    };
    let overclock = if version >= 13 {
        let percent = u32::from(r.u16()?);
        let remainder = u32::from(r.u16()?);
        let range = crate::system::OVERCLOCK_MIN..=crate::system::OVERCLOCK_MAX;
        if !range.contains(&percent) || remainder >= percent {
            return Err(invalid(format!(
                "overclock {percent}% with remainder {remainder} is invalid"
            )));
        }
        (percent, remainder)
    } else {
        (crate::system::OVERCLOCK_STOCK, 0)
    };
    let (undo, blit_shift) = if version >= 14 {
        let undo = if r.bool("undo log")? {
            let count = usize::from(r.u16()?);
            if count > MAX_UNDO_ENTRIES {
                return Err(invalid(format!("undo log of {count} entries is too long")));
            }
            let mut log = Vec::with_capacity(count);
            for _ in 0..count {
                let addr = r.u16()?;
                let old = r.u8()?;
                let general = matches!(addr, 0x0080..=0x03FF | 0xE000..=0xFFFF);
                if !general || log.last().is_some_and(|&(last, _)| last >= addr) {
                    return Err(invalid(format!("undo log address {addr:04X} is invalid")));
                }
                log.push((addr, old));
            }
            Some(log)
        } else {
            None
        };
        let blit_shift = if r.bool("blit shift")? {
            let x = i32::from(r.u16()? as i16);
            let y = i32::from(r.u16()? as i16);
            if x.abs() > MAX_BLIT_SHIFT || y.abs() > MAX_BLIT_SHIFT {
                return Err(invalid(format!("blit shift ({x}, {y}) is out of range")));
            }
            Some((x, y))
        } else {
            None
        };
        (undo, blit_shift)
    } else {
        (None, None)
    };
    let input_latch = if version >= 15 {
        Some((r.u16()?, r.input()?))
    } else {
        None
    };
    // Versions 7-11 stored Sonic Jam state after the machine fields; it is
    // handed on, uninterpreted, to whichever enhancement wrote it.
    let mut sections = Vec::new();
    if (7..12).contains(&version) {
        sections.push(StateSection {
            tag: LEGACY_TAG.to_owned(),
            state_version: version,
            data: r.bytes(r.data.len() - r.pos)?.to_vec(),
        });
    } else if version >= 12 {
        for _ in 0..r.u8()? {
            let tag_len = r.u8()?;
            let tag = std::str::from_utf8(r.bytes(usize::from(tag_len))?)
                .map_err(|_| invalid("enhancement section tag is not UTF-8"))?
                .to_owned();
            if tag.is_empty()
                || tag == LEGACY_TAG
                || sections.iter().any(|s: &StateSection| s.tag == tag)
            {
                return Err(invalid(format!(
                    "enhancement section tag {tag:?} is invalid"
                )));
            }
            let len = r.u32()? as usize;
            sections.push(StateSection {
                tag,
                state_version: version,
                data: r.bytes(len)?.to_vec(),
            });
        }
    }
    if r.pos != r.data.len() {
        return Err(invalid(format!(
            "{} unexpected bytes after the framebuffer",
            r.data.len() - r.pos
        )));
    }

    Ok(Snapshot {
        version,
        audio,
        machine,
        cpu,
        ram,
        vram,
        ext_ram,
        selected_cart,
        banks,
        timers,
        input,
        irq_requests,
        clock_timer_period,
        clock_timer_count,
        dma_busy,
        cycles,
        frame,
        framebuffer,
        launch,
        frame_owner,
        overclock,
        undo,
        blit_shift,
        input_latch,
        sections,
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
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    if len > MAX_STATE_SIZE {
        return Err(StateError::TooLarge(len));
    }
    let mut data = Vec::with_capacity(len as usize);
    file.take(MAX_STATE_SIZE + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_STATE_SIZE {
        return Err(StateError::TooLarge(data.len() as u64));
    }
    Ok(data)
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
