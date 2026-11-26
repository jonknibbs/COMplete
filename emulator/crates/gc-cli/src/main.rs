//! Command-line tools for the Game.com core: ROM inspection, disassembly,
//! headless runs and instruction traces (for diffing against MAME).

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{collections::BTreeMap, mem};

use clap::{Parser, Subcommand};
use gc_core::colour_pack::{self, ColourPack, Origin};
use gc_core::cpu::{decode, format_instr};
use gc_core::crc32::crc32;
use gc_core::regs;
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{Bios, Cart, StopReason, System, patches, png, savestate};

/// Suppresses informational startup messages (patches, cheats, state loads).
static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

macro_rules! note {
    ($($arg:tt)*) => {
        if !$crate::QUIET.load(std::sync::atomic::Ordering::Relaxed) {
            eprintln!($($arg)*);
        }
    };
}

mod check;
mod fixture;
mod smoke;

#[derive(Parser)]
#[command(version, about = "Tiger Game.com emulator tools")]
struct Cli {
    /// Directory containing the BIOS (and usually carts). Defaults to $GC_ROM_DIR,
    /// then to the repository's `Roms` folder when it exists.
    #[arg(long, global = true, env = "GC_ROM_DIR")]
    roms: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Identify the BIOS files in the ROM directory.
    Bios,
    /// Show a cartridge's size, CRC and header.
    Info { cart: PathBuf },
    /// List every cartridge in a directory (default: the ROM directory).
    Scan { dir: Option<PathBuf> },
    /// List built-in cartridge patches, optionally only those for one cart.
    Patches { cart: Option<PathBuf> },
    /// List built-in RAM-freeze cheats, optionally only those for one cart.
    Cheats { cart: Option<PathBuf> },
    /// Linear disassembly of ROM bytes.
    Disasm {
        /// `internal`, `kernel`, or a cartridge path.
        source: String,
        /// Byte offset into the source (hex).
        #[arg(long, default_value = "0", value_parser = parse_hex)]
        offset: u32,
        /// CPU address to display for the first byte (hex). Defaults to the
        /// address the bytes would have in the matching window.
        #[arg(long, value_parser = parse_hex)]
        base: Option<u32>,
        #[arg(long, default_value_t = 64)]
        count: usize,
    },
    /// Run headless for a number of frames.
    Run {
        #[arg(long)]
        cart: Option<PathBuf>,
        /// Cartridge for slot 2, e.g. to load a state saved with two carts.
        #[arg(long)]
        cart2: Option<PathBuf>,
        /// Number of frames to run, counted from the start (power-on or --load-state).
        #[arg(long, default_value_t = 60)]
        frames: u64,
        /// Write the final frame as an image: PNG if FILE ends in `.png`, else binary PPM.
        #[arg(long, value_name = "FILE")]
        screenshot: Option<PathBuf>,
        /// Write a PNG contact sheet of frames sampled every --every frames
        /// (plus the final frame), tiled row-major at native resolution.
        #[arg(long, value_name = "FILE")]
        sheet: Option<PathBuf>,
        /// Sampling interval for --sheet. Defaults to --frames / 16.
        #[arg(long, value_name = "N", requires = "sheet")]
        every: Option<u64>,
        /// Columns in the --sheet grid.
        #[arg(long, default_value_t = 4, requires = "sheet")]
        cols: usize,
        /// Apply verified colours to recognised scenes in a known BIOS.
        #[arg(long)]
        bios_color: bool,
        /// Colour cartridge frames with this colour pack (.gcpack).
        #[arg(long, value_name = "FILE")]
        colour_pack: Option<PathBuf>,
        /// Write the final frame's colour provenance as a false-colour PNG
        /// (unknown origin grey) and print its most common origins.
        #[arg(long, value_name = "FILE")]
        tags: Option<PathBuf>,
        /// Append every blit from ROM or extended RAM to FILE as tab-separated
        /// lines (frame, source, file offset, first pixel, width, height,
        /// transparent, destination x/y, reversed x/y), for colour-pack tools.
        #[arg(long, value_name = "FILE")]
        blit_log: Option<PathBuf>,
        /// Print where the final frame's pixel X,Y was drawn from (repeatable),
        /// with its offset in the 16 KiB bank's 256x256 artwork sheet.
        #[arg(long, value_name = "X,Y", value_parser = parse_point)]
        origin_at: Vec<(usize, usize)>,
        /// Append every frame's raw pen indices (200x160 bytes, 0-4, row-major) to FILE,
        /// for frame-accurate timing analysis.
        #[arg(long, value_name = "FILE")]
        dump_frames: Option<PathBuf>,
        /// First frame (counted like --frames) written by --dump-frames.
        #[arg(
            long,
            value_name = "FRAME",
            default_value_t = 0,
            requires = "dump_frames"
        )]
        dump_from: u64,
        /// Record emulated audio as a 48 kHz mono PCM WAV (experimental SG2 noise).
        #[arg(long, value_name = "FILE")]
        audio: Option<PathBuf>,
        /// Stop when this PC is reached (hex, repeatable).
        #[arg(long = "break", value_parser = parse_hex)]
        breakpoints: Vec<u32>,
        /// Scripted input `FRAME:BUTTON[:FRAMES]` (repeatable), e.g. `1200:a:5`.
        /// Buttons: up down left right menu pause sound a b c d power.
        /// FRAME counts from the start, like --frames.
        #[arg(long, value_parser = parse_press)]
        press: Vec<Press>,
        /// Scripted stylus tap `FRAME:X:Y[:FRAMES]` in 200x160 screen pixels.
        #[arg(long, value_parser = parse_tap)]
        tap: Vec<Tap>,
        #[command(flatten)]
        state: StateArgs,
    },
    /// Run scenario files (tests/scenarios/*.toml) and report one line each.
    Check {
        /// Scenario names or .toml paths. Defaults to every scenario.
        scenarios: Vec<String>,
        /// Record the current framebuffer hash into every checkpoint.
        #[arg(long)]
        bless: bool,
        /// Where failure screenshots are written.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
    /// Boot every cartridge in the ROM dir and report one row each. With a
    /// baseline (tests/smoke-baseline.tsv) only changed carts are printed.
    Smoke {
        /// Frames to run each cart.
        #[arg(long, default_value_t = 4000)]
        frames: u64,
        /// Scripted input, as for `run`. Default when no --press/--tap: tap the
        /// cartridge icon at frame 1200, then press A every 300 frames from 2100.
        #[arg(long, value_parser = parse_press)]
        press: Vec<Press>,
        /// Scripted stylus taps, as for `run`.
        #[arg(long, value_parser = parse_tap)]
        tap: Vec<Tap>,
        /// Write the results as the new baseline.
        #[arg(long)]
        bless: bool,
        /// Print every cart, not only those that changed.
        #[arg(long)]
        all: bool,
        /// Write a PNG contact sheet of every cart's final frame.
        #[arg(long, value_name = "FILE")]
        sheet: Option<PathBuf>,
        /// Columns in the --sheet grid.
        #[arg(long, default_value_t = 5)]
        cols: usize,
        /// Carts to run in parallel (default: CPU count).
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Profile sound-register writes and channel use while running a cartridge.
    AudioProfile {
        #[arg(long)]
        cart: PathBuf,
        /// Number of frames to profile, counted from the start (or --load-state).
        #[arg(long, default_value_t = 2000)]
        frames: u64,
        /// Begin counting at this frame, while still running from the start.
        #[arg(long, default_value_t = 0)]
        from_frame: u64,
        /// Scripted input `FRAME:BUTTON[:FRAMES]` (repeatable), e.g. `1200:a:5`.
        #[arg(long, value_parser = parse_press)]
        press: Vec<Press>,
        /// Scripted stylus tap `FRAME:X:Y[:FRAMES]` (repeatable).
        #[arg(long, value_parser = parse_tap)]
        tap: Vec<Tap>,
        #[command(flatten)]
        state: StateArgs,
    },
    /// Print one line per executed instruction (state after execution).
    Trace {
        #[arg(long)]
        cart: Option<PathBuf>,
        /// Maximum number of steps to execute.
        #[arg(long, default_value_t = 100_000)]
        steps: u64,
        /// Execute this many steps silently before printing.
        #[arg(long, default_value_t = 0)]
        skip: u64,
        /// Start printing when this PC is first executed (hex); combines with --skip.
        #[arg(long, value_parser = parse_hex)]
        from_pc: Option<u32>,
        /// Start printing at this frame, counted from the start like `run --frames`.
        #[arg(long, default_value_t = 0)]
        from_frame: u64,
        /// Stop after the first write to an address or range, e.g. `30` or `A000-DFFF`.
        #[arg(long, value_parser = parse_range)]
        until_write: Vec<(u16, u16)>,
        /// Stop when this PC is reached (hex, repeatable).
        #[arg(long = "break", value_parser = parse_hex)]
        breakpoints: Vec<u32>,
        /// Also print halted steps.
        #[arg(long)]
        show_halt: bool,
        /// Only print watched writes (see --until-write) and keep running.
        #[arg(long)]
        log_writes: bool,
        /// Scripted input, as for `run`.
        #[arg(long, value_parser = parse_press)]
        press: Vec<Press>,
        /// Scripted stylus taps, as for `run`.
        #[arg(long, value_parser = parse_tap)]
        tap: Vec<Tap>,
        /// Write the trace to a file instead of stdout.
        #[arg(long, short)]
        out: Option<PathBuf>,
        #[command(flatten)]
        state: StateArgs,
    },
    /// Validate a save state file and show what it needs and contains.
    State { file: PathBuf },
    /// Dump a memory region after an optional frame run or save-state restore.
    Dump {
        #[arg(long, value_enum)]
        region: DumpRegion,
        #[arg(long)]
        cart: Option<PathBuf>,
        #[arg(long)]
        cart2: Option<PathBuf>,
        /// Byte offset/address in hexadecimal.
        #[arg(long, default_value = "0", value_parser = parse_hex)]
        offset: u32,
        /// Number of bytes to dump (maximum 1 MiB).
        #[arg(long, default_value_t = 256)]
        count: usize,
        /// Run this many frames before reading memory.
        #[arg(long, default_value_t = 0)]
        frames: u64,
        /// Write raw bytes to this file; otherwise print a hex listing.
        #[arg(long, short)]
        out: Option<PathBuf>,
        #[command(flatten)]
        state: StateArgs,
    },
    /// Record selected on-chip RAM at each display-page flip.
    RamTrace {
        #[arg(long)]
        cart: PathBuf,
        #[arg(long)]
        cart2: Option<PathBuf>,
        /// Maximum number of vblanks to run, counted from the start or loaded state.
        #[arg(long, default_value_t = 3_600)]
        frames: u64,
        /// On-chip RAM addresses/ranges in hex, e.g. E1-EF,FC-FF.
        #[arg(long, default_value = "E1-EF,FC-FF")]
        addresses: String,
        /// Write the CSV trace to this file.
        #[arg(long, short)]
        out: PathBuf,
        /// Scripted input, as for `run`.
        #[arg(long, value_parser = parse_press)]
        press: Vec<Press>,
        /// Scripted stylus taps, as for `run`.
        #[arg(long, value_parser = parse_tap)]
        tap: Vec<Tap>,
        #[command(flatten)]
        state: StateArgs,
    },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum DumpRegion {
    Cpu,
    Ram,
    Vram,
    Ext,
    Internal,
    Kernel,
    Cart1,
    Cart2,
}

#[derive(clap::Args)]
struct StateArgs {
    /// Start from this save state instead of power-on. The BIOS and --cart
    /// must be the images the state was saved with.
    #[arg(long, value_name = "FILE")]
    load_state: Option<PathBuf>,
    /// Write a save state of the machine when the command stops.
    #[arg(long, value_name = "FILE")]
    save_state: Option<PathBuf>,
    #[command(flatten)]
    patches: PatchArgs,
    /// Enable a built-in cheat by id (repeatable); see `cheats`.
    #[arg(long = "cheat", value_name = "ID")]
    cheats: Vec<String>,
    /// Run the CPU faster than stock, keeping vblank, timers and sound at
    /// real time: a multiplier from 1 to 8, e.g. `2`, `1.5x` or `800%`.
    /// The Sonic high-refresh patch temporarily overrides this to 8x.
    #[arg(long, value_name = "MULT", default_value = "1", value_parser = parse_overclock)]
    overclock: u32,
    /// Give DMA transfers an estimated hardware duration instead of
    /// completing them instantly as MAME does. Slower games such as Batman
    /// and Robin then run at their real-hardware speed.
    #[arg(long)]
    dma_timing: bool,
    /// Drop interrupt requests that arrive while interrupts are masked, as
    /// MAME does, instead of latching them until the CPU can take them as
    /// the hardware does. Games then run faster than on hardware.
    #[arg(long)]
    mame_irq: bool,
    /// Start from a fixture's end state (tests/fixtures/NAME.toml), built and
    /// cached on first use. The fixture supplies the cart, patches and options.
    #[arg(long, value_name = "NAME", conflicts_with = "load_state")]
    fixture: Option<String>,
}

impl StateArgs {
    /// Power-on defaults: no state, patches, cheats or overclock.
    fn plain() -> Self {
        StateArgs {
            load_state: None,
            save_state: None,
            patches: PatchArgs {
                enable: Vec::new(),
                disable: Vec::new(),
            },
            cheats: Vec::new(),
            overclock: gc_core::system::OVERCLOCK_STOCK,
            dma_timing: false,
            mame_irq: false,
            fixture: None,
        }
    }
}

/// Parses an overclock multiplier into a whole percentage of stock speed.
fn parse_overclock(s: &str) -> Result<u32, String> {
    use gc_core::system::{OVERCLOCK_MAX, OVERCLOCK_MIN};
    let t = s.trim().to_ascii_lowercase();
    let percent = if let Some(p) = t.strip_suffix('%') {
        p.trim().parse::<f64>().ok()
    } else {
        t.strip_suffix('x')
            .unwrap_or(&t)
            .trim()
            .parse::<f64>()
            .ok()
            .map(|m| m * 100.0)
    }
    .filter(|p| p.is_finite())
    .ok_or_else(|| format!("bad overclock '{s}': use e.g. 2, 1.5x or 250%"))?
    .round();
    if !(f64::from(OVERCLOCK_MIN)..=f64::from(OVERCLOCK_MAX)).contains(&percent) {
        return Err(format!(
            "overclock '{s}' is outside {}x-{}x",
            OVERCLOCK_MIN / 100,
            OVERCLOCK_MAX / 100
        ));
    }
    Ok(percent as u32)
}

#[derive(clap::Args)]
struct PatchArgs {
    /// Enable a built-in cartridge patch by id (repeatable); see `patches`.
    #[arg(long = "patch", value_name = "ID")]
    enable: Vec<String>,
    /// Disable a patch that is on by default (repeatable).
    #[arg(long = "no-patch", value_name = "ID")]
    disable: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
struct Press {
    frame: u64,
    buttons: u16,
    frames: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tap {
    frame: u64,
    x: u32,
    y: u32,
    frames: u64,
}

fn button_from_name(name: &str) -> Option<u16> {
    use gc_core::button::*;
    Some(match name.to_ascii_lowercase().as_str() {
        "up" => UP,
        "down" => DOWN,
        "left" => LEFT,
        "right" => RIGHT,
        "menu" => MENU,
        "pause" => PAUSE,
        "sound" => SOUND,
        "a" => A,
        "b" => B,
        "c" => C,
        "d" => D,
        "power" => POWER,
        _ => return None,
    })
}

fn parse_press(s: &str) -> Result<Press, String> {
    let mut it = s.split(':');
    let frame = it
        .next()
        .and_then(|f| f.parse().ok())
        .ok_or(format!("bad frame in '{s}'"))?;
    let name = it.next().ok_or(format!("missing button in '{s}'"))?;
    let buttons = button_from_name(name).ok_or(format!("unknown button '{name}'"))?;
    let frames = match it.next() {
        Some(n) => n.parse().map_err(|_| format!("bad duration in '{s}'"))?,
        None => 5,
    };
    if it.next().is_some() {
        return Err(format!("too many fields in '{s}'"));
    }
    Ok(Press {
        frame,
        buttons,
        frames,
    })
}

fn parse_tap(s: &str) -> Result<Tap, String> {
    let mut it = s.split(':');
    let frame = it
        .next()
        .and_then(|f| f.parse().ok())
        .ok_or(format!("bad frame in '{s}'"))?;
    let x = it
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or(format!("bad x coordinate in '{s}'"))?;
    let y = it
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or(format!("bad y coordinate in '{s}'"))?;
    if x >= SCREEN_WIDTH as u32 || y >= SCREEN_HEIGHT as u32 {
        return Err(format!(
            "stylus coordinates must be within 200x160 pixels in '{s}'"
        ));
    }
    let frames = match it.next() {
        Some(n) => n.parse().map_err(|_| format!("bad duration in '{s}'"))?,
        None => 1,
    };
    if it.next().is_some() {
        return Err(format!("too many fields in '{s}'"));
    }
    Ok(Tap {
        frame,
        x,
        y,
        frames,
    })
}

fn parse_hex(s: &str) -> Result<u32, String> {
    let t = s
        .trim_start_matches('$')
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    u32::from_str_radix(t, 16).map_err(|e| format!("invalid hex number '{s}': {e}"))
}

fn parse_range(s: &str) -> Result<(u16, u16), String> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let lo = parse_hex(a)?;
    let hi = parse_hex(b)?;
    if lo > 0xFFFF || hi > 0xFFFF || lo > hi {
        return Err(format!("invalid address range '{s}'"));
    }
    Ok((lo as u16, hi as u16))
}

fn parse_ram_addresses(s: &str) -> Result<Vec<u16>, String> {
    let mut addresses = Vec::new();
    let mut seen = [false; gc_core::memory::RAM_SIZE];
    for part in s.split(',') {
        let (lo, hi) = parse_range(part.trim())?;
        if usize::from(hi) >= gc_core::memory::RAM_SIZE {
            return Err(format!(
                "RAM address range '{part}' must be within 0000-03FF"
            ));
        }
        for address in lo..=hi {
            if seen[usize::from(address)] {
                return Err(format!("RAM address {address:04X} appears more than once"));
            }
            seen[usize::from(address)] = true;
            addresses.push(address);
        }
    }
    if addresses.is_empty() {
        return Err("at least one RAM address is required".to_owned());
    }
    Ok(addresses)
}

type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
struct RegisterStats {
    writes: u64,
    min: Option<u8>,
    max: Option<u8>,
    values: [u64; 4],
}

impl RegisterStats {
    fn observe(&mut self, value: u8) {
        self.writes += 1;
        self.min = Some(self.min.map_or(value, |min| min.min(value)));
        self.max = Some(self.max.map_or(value, |max| max.max(value)));
        self.values[value as usize / 64] |= 1 << (value % 64);
    }

    fn distinct_values(&self) -> u32 {
        self.values.iter().map(|bits| bits.count_ones()).sum()
    }
}

#[derive(Default)]
struct DacWriterStats {
    writes: u64,
    source_min: Option<u32>,
    source_max: Option<u32>,
    output_min: Option<u8>,
    output_max: Option<u8>,
    output_values: [u64; 4],
    same_pointer: u64,
    next_byte_pointer: u64,
    other_pointer: u64,
    last_source_offset: Option<u32>,
}

impl DacWriterStats {
    fn observe(&mut self, source_offset: u32, value: u8) {
        self.writes += 1;
        self.source_min = Some(
            self.source_min
                .map_or(source_offset, |min| min.min(source_offset)),
        );
        self.source_max = Some(
            self.source_max
                .map_or(source_offset, |max| max.max(source_offset)),
        );
        self.output_min = Some(self.output_min.map_or(value, |min| min.min(value)));
        self.output_max = Some(self.output_max.map_or(value, |max| max.max(value)));
        self.output_values[value as usize / 64] |= 1 << (value % 64);
        if let Some(previous) = self.last_source_offset {
            if source_offset == previous {
                self.same_pointer += 1;
            } else if source_offset == previous.saturating_add(1) {
                self.next_byte_pointer += 1;
            } else {
                self.other_pointer += 1;
            }
        }
        self.last_source_offset = Some(source_offset);
    }
}

struct AudioWrite {
    addr: u16,
    value: u8,
    cycle: u64,
    pc: u16,
    code_source: String,
    code_offset: u32,
    rr2_source: String,
    rr2_offset: u32,
}

struct AudioProfile {
    registers: [RegisterStats; 0x80],
    cycles: u64,
    gate_cycles: u64,
    direct_cycles: u64,
    channel_cycles: [u64; 3],
    periods: [Option<(u16, u16)>; 3],
    attenuation: [Option<(u8, u8)>; 3],
    dac_writes: u64,
    direct_dac_writes: u64,
    dac_min: Option<u8>,
    dac_max: Option<u8>,
    dac_values: [u64; 4],
    dac_writer_locations: BTreeMap<(u16, String, u32, String), DacWriterStats>,
    last_dac_cycle: Option<u64>,
    dac_interval_count: u64,
    dac_interval_total: u64,
    dac_interval_min: Option<u64>,
    dac_interval_max: Option<u64>,
    dac_intervals: Vec<u64>,
}

impl Default for AudioProfile {
    fn default() -> Self {
        Self {
            registers: std::array::from_fn(|_| RegisterStats::default()),
            cycles: 0,
            gate_cycles: 0,
            direct_cycles: 0,
            channel_cycles: [0; 3],
            periods: [None; 3],
            attenuation: [None; 3],
            dac_writes: 0,
            direct_dac_writes: 0,
            dac_min: None,
            dac_max: None,
            dac_values: [0; 4],
            dac_writer_locations: BTreeMap::new(),
            last_dac_cycle: None,
            dac_interval_count: 0,
            dac_interval_total: 0,
            dac_interval_min: None,
            dac_interval_max: None,
            dac_intervals: Vec::new(),
        }
    }
}

impl AudioProfile {
    fn observe_write(&mut self, write: AudioWrite, ram: &[u8]) {
        let AudioWrite {
            addr,
            value,
            cycle,
            pc,
            code_source,
            code_offset,
            rr2_source,
            rr2_offset,
        } = write;
        self.registers[addr as usize].observe(value);
        if addr != regs::SGDA {
            return;
        }

        self.dac_writes += 1;
        self.dac_writer_locations
            .entry((pc, code_source, code_offset, rr2_source))
            .or_default()
            .observe(rr2_offset, value);
        self.dac_min = Some(self.dac_min.map_or(value, |min| min.min(value)));
        self.dac_max = Some(self.dac_max.map_or(value, |max| max.max(value)));
        self.dac_values[value as usize / 64] |= 1 << (value % 64);
        if ram[regs::SGC as usize] & 0x8F == 0x88 {
            self.direct_dac_writes += 1;
            if let Some(previous) = self.last_dac_cycle {
                let interval = cycle.saturating_sub(previous);
                self.dac_interval_count += 1;
                self.dac_interval_total += interval;
                self.dac_intervals.push(interval);
                self.dac_interval_min = Some(
                    self.dac_interval_min
                        .map_or(interval, |min| min.min(interval)),
                );
                self.dac_interval_max = Some(
                    self.dac_interval_max
                        .map_or(interval, |max| max.max(interval)),
                );
            }
            self.last_dac_cycle = Some(cycle);
        } else {
            self.last_dac_cycle = None;
        }
    }

    fn observe_state(&mut self, cycles: u64, ram: &[u8]) {
        self.cycles += cycles;
        let control = ram[regs::SGC as usize];
        if control & 0x80 != 0 {
            self.gate_cycles += cycles;
        } else {
            self.last_dac_cycle = None;
        }
        if control & 0x8F == 0x88 {
            self.direct_cycles += cycles;
        } else {
            self.last_dac_cycle = None;
        }
        let high_regs = [regs::SG0TH, regs::SG1TH, regs::SG2TH];
        let low_regs = [regs::SG0L, regs::SG1L, regs::SG2L];
        for channel in 0..3 {
            if control & 0x80 == 0 || control & (1 << channel) == 0 {
                continue;
            }
            let high = ram[high_regs[channel] as usize] as u16;
            let period = ((high & 15) << 8) | ram[(high_regs[channel] + 1) as usize] as u16;
            if period <= 1 {
                continue;
            }
            self.channel_cycles[channel] += cycles;
            self.periods[channel] = Some(
                self.periods[channel].map_or((period, period), |(min, max)| {
                    (min.min(period), max.max(period))
                }),
            );
            let volume = ram[low_regs[channel] as usize] & 31;
            self.attenuation[channel] = Some(
                self.attenuation[channel].map_or((volume, volume), |(min, max)| {
                    (min.min(volume), max.max(volume))
                }),
            );
        }
    }

    fn print(&self, cart: &Cart, frames: u64, actual_frames: u64, from_frame: u64) {
        println!("cartridge {}  CRC32 {:08X}", cart.title(), cart.file_crc);
        println!(
            "frames requested {frames}, completed {actual_frames}; measured frames {}..{} ({} cycles, {:.2} s)",
            from_frame,
            actual_frames,
            self.cycles,
            self.cycles as f64 / gc_core::system::CPU_HZ as f64
        );
        println!(
            "sound gate on {:.2}%  direct DAC {:.2}%",
            percent(self.gate_cycles, self.cycles),
            percent(self.direct_cycles, self.cycles)
        );
        for channel in 0..3 {
            let name = ["SG0", "SG1", "SG2"][channel];
            let active = self.channel_cycles[channel];
            if let (Some((min_period, max_period)), Some((min_volume, max_volume))) =
                (self.periods[channel], self.attenuation[channel])
            {
                println!(
                    "{name}: active {:.2}%  time constant {min_period}..{max_period}  attenuation {min_volume}..{max_volume}",
                    percent(active, self.cycles)
                );
            } else {
                println!("{name}: no valid active time-constant observed");
            }
        }
        println!(
            "SGDA writes {} ({} in direct mode), values {}..{} ({} distinct)",
            self.dac_writes,
            self.direct_dac_writes,
            self.dac_min
                .map_or_else(|| "n/a".to_owned(), |v| v.to_string()),
            self.dac_max
                .map_or_else(|| "n/a".to_owned(), |v| v.to_string()),
            self.dac_values
                .iter()
                .map(|bits| bits.count_ones())
                .sum::<u32>()
        );
        let mut writer_locations: Vec<_> = self.dac_writer_locations.iter().collect();
        writer_locations.sort_by(|(location_a, stats_a), (location_b, stats_b)| {
            stats_b
                .writes
                .cmp(&stats_a.writes)
                .then_with(|| location_a.cmp(location_b))
        });
        if !writer_locations.is_empty() {
            println!(
                "most frequent SGDA writers (PC => mapped code; rr2 => mapped address at write): {}",
                writer_locations
                    .iter()
                    .take(5)
                    .map(|((pc, source, offset, data_source), stats)| {
                        format!(
                            "{pc:04X} => {source}+{offset:06X}; rr2 {data_source}+{:06X}..{:06X} ({} writes; DAC {:02X}..{:02X}, {} values; rr2 same/+1/other {}/{}/{})",
                            stats.source_min.unwrap_or_default(),
                            stats.source_max.unwrap_or_default(),
                            stats.writes,
                            stats.output_min.unwrap_or_default(),
                            stats.output_max.unwrap_or_default(),
                            stats.output_values.iter().map(|bits| bits.count_ones()).sum::<u32>(),
                            stats.same_pointer,
                            stats.next_byte_pointer,
                            stats.other_pointer
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if let Some(mean) = self.dac_interval_total.checked_div(self.dac_interval_count) {
            let min = self.dac_interval_min.unwrap_or_default();
            let max = self.dac_interval_max.unwrap_or_default();
            let mut intervals = self.dac_intervals.clone();
            intervals.sort_unstable();
            let median = intervals[intervals.len() / 2];
            let p95 = intervals[(intervals.len() - 1) * 95 / 100];
            println!(
                "direct SGDA intervals: mean {mean} cycles, median {median} ({:.1} Hz), p95 {p95}, min {min}, max {max}",
                if median == 0 {
                    0.0
                } else {
                    gc_core::system::CPU_HZ as f64 / median as f64
                }
            );
        }
        println!("sound register writes:");
        for addr in regs::SGC..=regs::SGDA {
            print_register(self, addr);
        }
        for addr in regs::SG0W0..=(regs::SG1W0 + 15) {
            print_register(self, addr);
        }
    }
}

fn mapped_memory_location(sys: &System, addr: u16) -> (String, u32) {
    match addr {
        0x1000..=0x1FFF => ("Internal BIOS".to_owned(), (addr - 0x1000) as u32),
        0x2000..=0x9FFF => {
            let bank = sys.bus.banks[((addr - 0x2000) / 0x2000) as usize];
            let offset = bank.offset + u32::from(addr & 0x1FFF);
            match bank.source {
                gc_core::memory::BankSource::Kernel => ("Kernel BIOS".to_owned(), offset),
                gc_core::memory::BankSource::Cart(slot) => (format!("Cart{}", slot + 1), offset),
            }
        }
        0x0000..=0x03FF => ("On-chip RAM".to_owned(), u32::from(addr)),
        0x0400..=0x0FFF => ("Unmapped".to_owned(), u32::from(addr)),
        0xA000..=0xDFFF => ("VRAM".to_owned(), u32::from(addr - 0xA000)),
        0xE000..=0xFFFF => ("Extended RAM".to_owned(), u32::from(addr - 0xE000)),
    }
}

fn percent(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 * 100.0 / whole as f64
    }
}

fn print_register(profile: &AudioProfile, addr: u16) {
    let stats = &profile.registers[addr as usize];
    if stats.writes == 0 {
        return;
    }
    if addr >= regs::SG0W0 {
        println!(
            "  {:<7} writes {:>8}  values {:>3}",
            regs::name(addr).unwrap_or(""),
            stats.writes,
            stats.distinct_values()
        );
    } else {
        println!(
            "  {:<7} writes {:>8}  values {:>3}  range {:02X}..{:02X}",
            regs::name(addr).unwrap_or(""),
            stats.writes,
            stats.distinct_values(),
            stats.min.unwrap_or_default(),
            stats.max.unwrap_or_default()
        );
    }
}

fn main() -> ExitCode {
    let mut cli = Cli::parse();
    if cli.roms.is_none() {
        let default = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Roms");
        cli.roms = default.is_dir().then_some(default);
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn rom_dir(cli_dir: &Option<PathBuf>) -> AnyResult<&Path> {
    cli_dir
        .as_deref()
        .ok_or_else(|| "no ROM directory: pass --roms <dir> or set GC_ROM_DIR".into())
}

fn load_bios(dir: &Option<PathBuf>) -> AnyResult<Bios> {
    Ok(Bios::find_in_dir(rom_dir(dir)?)?)
}

/// Builds the machine and restores `--load-state` if given. Returns the
/// frame the run starts at; scripted frame numbers are relative to it.
fn start_system(
    dir: &Option<PathBuf>,
    cart: &Option<PathBuf>,
    state: &StateArgs,
) -> AnyResult<(System, u64)> {
    start_system_with_carts(dir, [cart.clone(), None], state)
}

fn start_system_with_carts(
    dir: &Option<PathBuf>,
    carts: [Option<PathBuf>; 2],
    state: &StateArgs,
) -> AnyResult<(System, u64)> {
    if let Some(name) = &state.fixture {
        if carts.iter().any(Option::is_some)
            || !state.patches.enable.is_empty()
            || !state.patches.disable.is_empty()
            || !state.cheats.is_empty()
        {
            return Err(format!(
                "--fixture {name} supplies the cart, patches and cheats; drop the other options"
            )
            .into());
        }
        let setup = fixture::prepare(dir, name)?;
        let mut fixed = setup.state;
        fixed.save_state = state.save_state.clone();
        return start_system_with_carts(dir, [setup.cart, None], &fixed);
    }
    let mut sys = System::new(load_bios(dir)?);
    sys.set_overclock(state.overclock);
    if state.dma_timing {
        sys.set_dma_timing(true);
        note!("DMA timing on");
    }
    if state.mame_irq {
        sys.set_irq_latch(false);
        note!("MAME interrupt handling");
    }
    let enable = patches::resolve(&state.patches.enable)?;
    let disable = patches::resolve(&state.patches.disable)?;
    let mut used = Vec::new();
    for (slot, path) in carts.iter().enumerate() {
        if let Some(path) = path {
            let mut cart = Cart::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let chosen: Vec<_> = cart
                .available_patches()
                .filter(|p| {
                    (p.default_enabled || enable.iter().any(|e| e.id == p.id))
                        && !disable.iter().any(|d| d.id == p.id)
                })
                .collect();
            if !chosen.is_empty() {
                cart = cart
                    .with_patches(&chosen)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                for p in &chosen {
                    note!("patch {} enabled on {}", p.id, path.display());
                }
            }
            used.extend(cart.available_patches().map(|p| p.id));
            sys.insert_cart(slot, cart);
        }
    }
    for p in enable.iter().chain(&disable) {
        if !used.contains(&p.id) {
            return Err(format!(
                "patch '{}' is for {} (CRC32 {:08X}), which is not inserted",
                p.id, p.game, p.cart_crc
            )
            .into());
        }
    }
    if sys.patch_overclock().is_some() {
        note!(
            "CPU overclock {}% (high-refresh patch override)",
            sys.overclock()
        );
    } else if sys.overclock() != gc_core::system::OVERCLOCK_STOCK {
        note!("CPU overclock {}%", sys.overclock());
    }
    let cheats = gc_core::cheats::resolve(&state.cheats)?;
    for cheat in &cheats {
        if !sys
            .bus
            .carts
            .iter()
            .flatten()
            .any(|cart| cart.original_crc == cheat.cart_crc && cart.file_size == cheat.cart_size)
        {
            return Err(format!(
                "cheat '{}' is for CRC32 {:08X}, which is not inserted",
                cheat.id, cheat.cart_crc
            )
            .into());
        }
        note!(
            "cheat {} enabled (freeze {:04X} at {:02X})",
            cheat.id,
            cheat.address,
            cheat.value
        );
    }
    sys.set_cheats(cheats)?;
    if let Some(path) = &state.load_state {
        let data = savestate::read_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        sys.load_state(&data)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        note!(
            "loaded state {} (frame {}, pc {:04X})",
            path.file_name().unwrap_or_default().to_string_lossy(),
            sys.frame,
            sys.cpu.pc
        );
    }
    let start = sys.frame;
    Ok((sys, start))
}

fn patch_tags(p: &patches::Patch) -> String {
    let mut tags = vec![if p.changes_rom() {
        "rom edit"
    } else if p.runtime_effect.is_some() {
        "emulator runtime"
    } else {
        "display only"
    }];
    tags.push(if p.default_enabled {
        "default on"
    } else {
        "default off"
    });
    if p.experimental {
        tags.push("experimental");
    }
    format!(" [{}]", tags.join(", "))
}

fn finish_state(sys: &System, state: &StateArgs) -> AnyResult<()> {
    if let Some(path) = &state.save_state {
        savestate::write_file(path, &sys.save_state())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!("saved state {} (frame {})", path.display(), sys.frame);
    }
    Ok(())
}

fn parse_point(text: &str) -> Result<(usize, usize), String> {
    let (x, y) = text.split_once(',').ok_or("expected X,Y")?;
    let x: usize = x.trim().parse().map_err(|_| "bad X")?;
    let y: usize = y.trim().parse().map_err(|_| "bad Y")?;
    if x >= SCREEN_WIDTH || y >= SCREEN_HEIGHT {
        return Err(format!(
            "point must be within {SCREEN_WIDTH}x{SCREEN_HEIGHT}"
        ));
    }
    Ok((x, y))
}

/// Prints the origin of screen pixels, for writing colour-pack specs.
fn print_origins(sys: &System, points: &[(usize, usize)]) {
    let (Some(tags), false) = (sys.screen_tags(), points.is_empty()) else {
        return;
    };
    let probe = sys.colour_probe();
    for &(x, y) in points {
        let i = y * SCREEN_WIDTH + x;
        let what = match probe.origin(tags[i], &sys.bus.carts) {
            Origin::Pixel {
                source,
                offset,
                pixel,
            } => {
                let sheet_x = (offset % 64) * 4 + usize::from(pixel);
                let sheet_y = (offset % 0x4000) / 64;
                format!(
                    "{source:?} artwork {offset:06X}.{pixel}: bank {:02X} sheet ({sheet_x}, {sheet_y}), ramp {:?}",
                    offset / 0x4000,
                    probe.tag_ramp(tags[i], &sys.bus.carts)
                )
                .to_lowercase()
            }
            Origin::Writer { source, offset } => {
                format!("{source:?} writer {offset:06X}").to_lowercase()
            }
            other => format!("{other:?}").to_lowercase(),
        };
        println!("origin ({x}, {y}) shade {}: {what}", sys.framebuffer[i]);
    }
}

/// Appends the last completed frame's blits from ROM and extended RAM.
fn write_blits(sys: &System, frame: u64, log: &mut impl Write) -> AnyResult<()> {
    use gc_core::graphics::DmaRegion;
    let Some(done) = sys.bus.graphics_trace().and_then(|t| t.completed()) else {
        return Ok(());
    };
    for blit in &done.blits {
        let address = blit.source.address();
        let (source, offset) = match blit.source.region {
            DmaRegion::CartridgeRom(slot) => {
                let Some(offset) = sys.bus.carts[slot]
                    .as_ref()
                    .and_then(|cart| cart.file_offset(address))
                else {
                    continue;
                };
                ("cart", offset)
            }
            DmaRegion::KernelRom => ("kernel", address),
            DmaRegion::ExtendedRam => ("ext", address),
            DmaRegion::Vram => continue,
        };
        writeln!(
            log,
            "{frame}	{source}	{offset:06X}	{}	{}	{}	{}	{}	{}	{}	{}",
            blit.source_x & 3,
            blit.width,
            blit.height,
            u8::from(blit.transparent_zero),
            blit.destination_x,
            blit.destination_y,
            u8::from(blit.reverse_source_x),
            u8::from(blit.reverse_source_y),
        )?;
    }
    Ok(())
}

/// Writes the provenance PNG and prints coverage and the commonest origins.
fn write_tags(sys: &System, path: &Path) -> AnyResult<()> {
    let tags = sys.screen_tags().ok_or("colour tracking is off")?;
    std::fs::write(
        path,
        png::encode_rgba(SCREEN_WIDTH, SCREEN_HEIGHT, &colour_pack::tags_rgba(tags)),
    )?;
    println!("wrote {}", path.display());
    let probe = sys.colour_probe();
    let coverage = probe.coverage(tags, &sys.bus.carts);
    let total = tags.len() as f64 / 100.0;
    println!(
        "colour coverage: {:.1}% coloured, {:.1}% known origin but uncoloured, {:.1}% unknown",
        coverage.coloured as f64 / total,
        coverage.uncoloured as f64 / total,
        coverage.unknown as f64 / total
    );
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for &tag in tags {
        let label = match probe.origin(tag, &sys.bus.carts) {
            Origin::Unknown => "unknown".to_owned(),
            Origin::OtherCart => "other cartridge".to_owned(),
            // Group source pixels by their 64-byte artwork row.
            Origin::Pixel { source, offset, .. } => {
                format!("{source:?} artwork row {:06X}", offset & !63).to_lowercase()
            }
            Origin::Writer { source, offset } => {
                format!("{source:?} writer {offset:06X}").to_lowercase()
            }
        };
        *counts.entry(label).or_default() += 1;
    }
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (label, n) in counts.iter().take(12) {
        println!("  {n:>6}  {label}");
    }
    Ok(())
}

fn run(cli: Cli) -> AnyResult<()> {
    match cli.cmd {
        Cmd::Check {
            scenarios,
            bless,
            out,
        } => check::run(&cli.roms, &scenarios, bless, out)?,
        Cmd::Smoke {
            frames,
            press,
            tap,
            bless,
            all,
            sheet,
            cols,
            jobs,
        } => {
            let (press, tap) = if press.is_empty() && tap.is_empty() {
                smoke::default_input(frames)
            } else {
                (press, tap)
            };
            smoke::run(
                &cli.roms,
                smoke::Options {
                    frames,
                    press,
                    tap,
                    bless,
                    all,
                    sheet,
                    cols,
                    jobs,
                },
            )?
        }
        Cmd::Bios => {
            let info = load_bios(&cli.roms)?.info();
            let tag = |ok: bool| if ok { "known good" } else { "UNKNOWN" };
            println!(
                "internal ROM CRC32 {:08X} ({})",
                info.internal_crc,
                tag(info.internal_known())
            );
            println!(
                "kernel ROM   CRC32 {:08X} ({})",
                info.kernel_crc,
                tag(info.kernel_known())
            );
        }
        Cmd::Info { cart } => {
            let c = Cart::load(&cart)?;
            println!("file      {}", cart.display());
            println!("size      {} bytes (0x{:X})", c.file_size, c.file_size);
            println!("crc32     {:08X}", c.file_crc);
            match &c.header {
                Some(h) => {
                    println!("header at 0x{:05X}", h.offset);
                    println!("title     {}", h.title);
                    println!("game id   {:04X}", h.game_id);
                    println!(
                        "entry     bank {:02X} addr {:04X} (tentative)",
                        h.entry_bank(),
                        h.entry_addr()
                    );
                    let (b, x, y) = h.icon();
                    println!("icon      bank {b:02X} x {x:02X} y {y:02X} (tentative)");
                    let hex: Vec<String> = h.raw.iter().map(|b| format!("{b:02X}")).collect();
                    println!("raw       {}", hex.join(" "));
                }
                None => println!("header    not found"),
            }
            for p in c.available_patches() {
                println!("patch     {}{}", p.id, patch_tags(p));
            }
        }
        Cmd::Patches { cart } => {
            let list: Vec<&patches::Patch> = match &cart {
                Some(path) => Cart::load(path)
                    .map_err(|e| format!("{}: {e}", path.display()))?
                    .available_patches()
                    .collect(),
                None => patches::PATCHES.iter().collect(),
            };
            if list.is_empty() {
                println!("no patches");
            }
            for p in list {
                println!("{}{}", p.id, patch_tags(p));
                println!(
                    "  {} - {} (CRC32 {:08X}, {} KiB)",
                    p.game,
                    p.name,
                    p.cart_crc,
                    p.cart_size / 1024
                );
                println!("  {}", p.description);
            }
        }
        Cmd::Cheats { cart } => {
            let mut list = gc_core::cheats::builtin();
            if let Some(path) = &cart {
                let c = Cart::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
                list.retain(|ch| ch.cart_crc == c.original_crc && ch.cart_size == c.file_size);
            }
            if list.is_empty() {
                println!("no cheats");
            }
            for ch in list {
                println!("{}", ch.id);
                println!(
                    "  {} (CRC32 {:08X}, {} KiB): freeze {:04X} at {:02X}",
                    ch.name,
                    ch.cart_crc,
                    ch.cart_size / 1024,
                    ch.address,
                    ch.value
                );
            }
        }
        Cmd::Scan { dir } => {
            let dir = match dir {
                Some(d) => d,
                None => rom_dir(&cli.roms)?.to_owned(),
            };
            let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("tgc") || e.eq_ignore_ascii_case("bin")
                    })
                })
                .collect();
            paths.sort();
            println!(
                "{:<10} {:>8} {:<10} {:<6} file",
                "title", "size", "crc32", "id"
            );
            for p in paths {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                // Files of non-cart sizes (BIOS images etc.) are skipped.
                if let Ok(c) = Cart::load(&p) {
                    let id = c
                        .header
                        .as_ref()
                        .map_or("-".to_owned(), |h| format!("{:04X}", h.game_id));
                    println!(
                        "{:<10} {:>7}K {:08X}   {:<6} {name}",
                        c.title(),
                        c.file_size / 1024,
                        c.file_crc,
                        id
                    );
                }
            }
        }
        Cmd::Disasm {
            source,
            offset,
            base,
            count,
        } => {
            let (data, default_base): (Vec<u8>, u32) = match source.as_str() {
                "internal" => (load_bios(&cli.roms)?.internal.to_vec(), 0x1000 + offset),
                "kernel" => (
                    load_bios(&cli.roms)?.kernel.to_vec(),
                    0x2000 | (offset & 0x1FFF),
                ),
                path => (
                    Cart::load(Path::new(path))?.rom.to_vec(),
                    0x2000 | (offset & 0x1FFF),
                ),
            };
            let base = base.unwrap_or(default_base) as u16;
            let start = offset as usize;
            if start >= data.len() {
                return Err(
                    format!("offset 0x{offset:X} is past the end (0x{:X})", data.len()).into(),
                );
            }
            let mut addr = base;
            let mut pos = start;
            for _ in 0..count {
                if pos >= data.len() {
                    break;
                }
                let instr = decode(addr, |a| {
                    data.get(pos + a.wrapping_sub(addr) as usize)
                        .copied()
                        .unwrap_or(0)
                });
                println!("{}", format_instr(&instr));
                pos += instr.len as usize;
                addr = addr.wrapping_add(instr.len as u16);
            }
        }
        Cmd::Run {
            cart,
            cart2,
            frames,
            screenshot,
            sheet,
            every,
            cols,
            bios_color,
            colour_pack,
            tags,
            blit_log,
            origin_at,
            dump_frames,
            dump_from,
            audio,
            breakpoints,
            press,
            tap,
            state,
        } => {
            const MAX_SHEET_TILES: usize = 64;
            let every = every.unwrap_or(frames / 16).max(1);
            let mut sheet_tiles: Vec<(u64, Vec<u8>)> = Vec::new();
            let (mut sys, start) = start_system_with_carts(&cli.roms, [cart, cart2], &state)?;
            let mut blit_log = blit_log
                .as_ref()
                .map(|path| {
                    File::create(path)
                        .map(BufWriter::new)
                        .map_err(|e| format!("{}: {e}", path.display()))
                })
                .transpose()?;
            if let Some(log) = &mut blit_log {
                sys.set_graphics_tracing(true);
                writeln!(
                    log,
                    "frame	source	offset	pixel	width	height	transparent	dest_x	dest_y	reverse_x	reverse_y"
                )?;
            }
            if tags.is_some() || !origin_at.is_empty() {
                sys.set_colour_tracking(true);
            }
            if let Some(path) = &colour_pack {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                let pack =
                    ColourPack::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
                if !sys.bus.carts.iter().flatten().any(|c| pack.matches_cart(c)) {
                    eprintln!(
                        "colour pack {} is for cartridge CRC32 {:08X}; no inserted cartridge matches",
                        path.display(),
                        pack.cart_crc
                    );
                }
                sys.set_colour_pack(Some(pack));
            }
            if bios_color && !sys.bios_color_supported() {
                eprintln!(
                    "BIOS colour unavailable for internal/external BIOS CRC32 {:08X}/{:08X}; using the LCD palette",
                    sys.bus.bios.info().internal_crc,
                    sys.bus.bios.info().kernel_crc
                );
            }
            let mut frame_dump = dump_frames
                .as_ref()
                .map(|path| File::create(path).map(BufWriter::new))
                .transpose()?;
            let mut recording = audio
                .as_ref()
                .map(|path| {
                    hound::WavWriter::create(
                        path,
                        hound::WavSpec {
                            channels: 1,
                            sample_rate: gc_core::audio::SAMPLE_RATE,
                            bits_per_sample: 16,
                            sample_format: hound::SampleFormat::Int,
                        },
                    )
                })
                .transpose()?;
            sys.bus.audio.set_capture(recording.is_some());
            sys.breakpoints = breakpoints.iter().map(|&b| b as u16).collect();
            let mut reason = StopReason::Done;
            while sys.frame - start < frames {
                apply_input(&mut sys, start, &press, &tap);
                reason = sys.run_frame();
                if let Some(log) = &mut blit_log {
                    write_blits(&sys, sys.frame - start, log)?;
                }
                if let Some(writer) = &mut frame_dump
                    && sys.frame - start > dump_from
                {
                    writer.write_all(&sys.framebuffer[..])?;
                }
                let n = sys.frame - start;
                if sheet.is_some() && n % every == 0 && sheet_tiles.len() < MAX_SHEET_TILES {
                    sheet_tiles.push((n, sys.framebuffer_rgba_with_bios_color(bios_color)));
                }
                if let Some(writer) = &mut recording {
                    let dropped = sys.bus.audio.take_dropped_samples();
                    if dropped != 0 {
                        return Err(
                            format!("Audio capture overrun: dropped {dropped} samples").into()
                        );
                    }
                    for sample in sys.bus.audio.drain_samples() {
                        writer.write_sample(sample)?;
                    }
                }
                if reason != StopReason::Done {
                    break;
                }
            }
            println!("stopped: {reason:?}");
            if let Some(writer) = recording {
                writer.finalize()?;
                println!("wrote audio {}", audio.as_ref().unwrap().display());
            }
            println!(
                "frames {}  cycles {}  pc {:04X}",
                sys.frame, sys.cycles, sys.cpu.pc
            );
            println!("framebuffer crc32 {:08X}", crc32(&sys.framebuffer[..]));
            if let Some(mut writer) = frame_dump {
                writer.flush()?;
                println!("wrote frames {}", dump_frames.as_ref().unwrap().display());
            }
            if let Some(path) = screenshot {
                if is_png(&path) {
                    let rgba = sys.framebuffer_rgba_with_bios_color(bios_color);
                    std::fs::write(&path, png::encode_rgba(SCREEN_WIDTH, SCREEN_HEIGHT, &rgba))?;
                } else {
                    write_ppm(&path, &sys, bios_color)?;
                }
                println!("wrote {}", path.display());
            }
            if let Some(path) = tags {
                write_tags(&sys, &path)?;
            }
            print_origins(&sys, &origin_at);
            if let Some(path) = sheet {
                let n = sys.frame - start;
                if sheet_tiles.last().is_none_or(|(f, _)| *f != n) {
                    if sheet_tiles.len() == MAX_SHEET_TILES {
                        sheet_tiles.pop();
                    }
                    sheet_tiles.push((n, sys.framebuffer_rgba_with_bios_color(bios_color)));
                }
                let tiles: Vec<&[u8]> = sheet_tiles.iter().map(|(_, t)| &t[..]).collect();
                let (w, h, rgba) =
                    png::contact_sheet(SCREEN_WIDTH, SCREEN_HEIGHT, cols, &tiles, [255, 0, 255]);
                std::fs::write(&path, png::encode_rgba(w, h, &rgba))?;
                let list: Vec<String> = sheet_tiles.iter().map(|(f, _)| f.to_string()).collect();
                println!(
                    "wrote {} ({w}x{h}, {} cols) frames {}",
                    path.display(),
                    cols.clamp(1, tiles.len()),
                    list.join(",")
                );
            }
            finish_state(&sys, &state)?;
        }
        Cmd::AudioProfile {
            cart,
            frames,
            from_frame,
            press,
            tap,
            state,
        } => {
            if from_frame >= frames {
                return Err("--from-frame must be less than --frames".into());
            }
            let (mut sys, start) = start_system(&cli.roms, &Some(cart), &state)?;
            sys.bus.write_watches = vec![(regs::SGC, regs::SGDA), (regs::SG0W0, regs::SG1W0 + 15)];
            sys.bus.log_all_writes = true;
            let mut profile = AudioProfile::default();
            while sys.frame - start < frames {
                apply_input(&mut sys, start, &press, &tap);
                sys.bus.watch_hit = None;
                let cycles_before = sys.cycles;
                sys.step();
                let elapsed = sys.cycles - cycles_before;
                let measuring = sys.frame - start >= from_frame;
                let mut hits = mem::take(&mut sys.bus.write_hits);
                if measuring {
                    profile.observe_state(elapsed, &sys.bus.ram);
                    for hit in hits.drain(..) {
                        let (source, source_offset) = mapped_memory_location(&sys, sys.cpu.last_pc);
                        let (data_source, data_offset) =
                            mapped_memory_location(&sys, sys.cpu.rr(2));
                        profile.observe_write(
                            AudioWrite {
                                addr: hit.addr,
                                value: hit.value,
                                cycle: cycles_before,
                                pc: sys.cpu.last_pc,
                                code_source: source,
                                code_offset: source_offset,
                                rr2_source: data_source,
                                rr2_offset: data_offset,
                            },
                            &sys.bus.ram,
                        );
                    }
                } else {
                    hits.clear();
                }
                sys.bus.write_hits = hits;
                sys.bus.watch_hit = None;
            }
            let loaded_cart = sys.bus.carts[0]
                .as_ref()
                .ok_or("audio-profile requires a cartridge in slot 1")?;
            profile.print(loaded_cart, frames, sys.frame - start, from_frame);
            finish_state(&sys, &state)?;
        }
        Cmd::Trace {
            cart,
            steps,
            skip,
            from_pc,
            from_frame,
            until_write,
            breakpoints,
            show_halt,
            log_writes,
            press,
            tap,
            out,
            state,
        } => {
            let (mut sys, start) = start_system(&cli.roms, &cart, &state)?;
            sys.bus.write_watches = until_write;
            let breakpoints: Vec<u16> = breakpoints.iter().map(|&b| b as u16).collect();
            let mut w: Box<dyn Write> = match out {
                Some(p) => Box::new(BufWriter::new(File::create(p)?)),
                None => Box::new(BufWriter::new(io::stdout().lock())),
            };
            let mut started = from_pc.is_none();
            for n in 0..steps {
                let cycles_before = sys.cycles;
                apply_input(&mut sys, start, &press, &tap);
                if !started && Some(sys.cpu.pc as u32) == from_pc {
                    started = true;
                }
                let info = sys.step();
                if log_writes {
                    if let Some(hit) = sys.bus.watch_hit.take() {
                        writeln!(
                            w,
                            "{cycles_before:>10} frame {:>5} pc {:04X}  [{:04X}] <- {:02X}",
                            sys.frame, sys.cpu.last_pc, hit.addr, hit.value
                        )?;
                    }
                    continue;
                }
                if started && n >= skip && sys.frame - start >= from_frame {
                    if let Some(v) = info.took_interrupt {
                        writeln!(w, "{cycles_before:>10}  ---- interrupt via vector {v:04X}")?;
                    }
                    if !info.halted || show_halt {
                        write_trace_line(&mut w, &sys, cycles_before, info.halted)?;
                    }
                }
                if let Some(hit) = sys.bus.watch_hit.take() {
                    writeln!(
                        w,
                        "write watch: [{:04X}] <- {:02X} at pc {:04X}",
                        hit.addr, hit.value, sys.cpu.last_pc
                    )?;
                    break;
                }
                if !sys.cpu.halted && breakpoints.contains(&sys.cpu.pc) {
                    writeln!(w, "breakpoint at {:04X}", sys.cpu.pc)?;
                    break;
                }
            }
            w.flush()?;
            drop(w);
            finish_state(&sys, &state)?;
        }
        Cmd::State { file } => {
            let data =
                savestate::read_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let info = savestate::inspect(&data).map_err(|e| format!("{}: {e}", file.display()))?;
            let m = &info.machine;
            println!("file      {}", file.display());
            println!("version   {}", info.version);
            println!("internal  CRC32 {:08X}", m.internal_crc);
            println!("kernel    CRC32 {:08X}", m.kernel_crc);
            for (slot, cart) in m.carts.iter().enumerate() {
                match cart {
                    Some(c) => println!("slot {slot}    {c}"),
                    None => println!("slot {slot}    empty"),
                }
            }
            println!(
                "frame     {}  cycles {}  pc {:04X}{}",
                info.frame,
                info.cycles,
                info.pc,
                if info.halted { "  (halted)" } else { "" }
            );
            if let Some(dir) = &cli.roms {
                let bios = Bios::find_in_dir(dir)
                    .map_err(|error| format!("{}: {error}", dir.display()))?;
                let sys = System::new(bios);
                let ours = sys.machine_id();
                let ok = ours.internal_crc == m.internal_crc && ours.kernel_crc == m.kernel_crc;
                println!(
                    "bios      {}",
                    if ok {
                        "matches ROM directory"
                    } else {
                        "DOES NOT match ROM directory"
                    }
                );
            }
        }
        Cmd::Dump {
            region,
            cart,
            cart2,
            offset,
            count,
            frames,
            out,
            state,
        } => {
            if count == 0 || count > 0x10_0000 {
                return Err("dump count must be between 1 and 1048576 bytes".into());
            }
            let (mut sys, start) = start_system_with_carts(&cli.roms, [cart, cart2], &state)?;
            while sys.frame - start < frames {
                let reason = sys.run_frame();
                if reason != StopReason::Done {
                    return Err(format!("execution stopped before dump: {reason:?}").into());
                }
            }
            let bytes = dump_memory(&sys, region, offset as usize, count)?;
            if let Some(path) = out {
                std::fs::write(&path, &bytes)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                println!("wrote {} bytes to {}", bytes.len(), path.display());
            } else {
                for (line, chunk) in bytes.chunks(16).enumerate() {
                    let address = offset as usize + line * 16;
                    let hex = chunk
                        .iter()
                        .map(|byte| format!("{byte:02X}"))
                        .collect::<Vec<_>>()
                        .join(" ");
                    println!("{address:06X}: {hex}");
                }
            }
            finish_state(&sys, &state)?;
        }
        Cmd::RamTrace {
            cart,
            cart2,
            frames,
            addresses,
            out,
            press,
            tap,
            state,
        } => {
            if frames == 0 {
                return Err("--frames must be greater than zero".into());
            }
            let addresses = parse_ram_addresses(&addresses)?;
            let (mut sys, start) = start_system_with_carts(&cli.roms, [Some(cart), cart2], &state)?;
            let mut writer = BufWriter::new(File::create(&out)?);
            write_ram_trace_header(&mut writer, &addresses)?;
            let mut old_page = sys.bus.reg(regs::LCDC) & 0x40;
            let mut loops = 0u64;
            while sys.frame - start < frames {
                apply_input(&mut sys, start, &press, &tap);
                sys.step();
                let page = sys.bus.reg(regs::LCDC) & 0x40;
                if page != old_page {
                    loops += 1;
                    write_ram_trace_row(&mut writer, loops, &sys, &addresses)?;
                    old_page = page;
                }
            }
            writer.flush()?;
            println!(
                "recorded {loops} page flips over {} vblanks to {}",
                sys.frame - start,
                out.display()
            );
            finish_state(&sys, &state)?;
        }
    }
    Ok(())
}

fn write_ram_trace_header(writer: &mut dyn Write, addresses: &[u16]) -> io::Result<()> {
    write!(writer, "loop,frame,cycles,pc")?;
    for address in addresses {
        write!(writer, ",ram_{address:02X}")?;
    }
    writeln!(writer)
}

fn write_ram_trace_row(
    writer: &mut dyn Write,
    loop_number: u64,
    sys: &System,
    addresses: &[u16],
) -> io::Result<()> {
    write!(
        writer,
        "{loop_number},{},{},{:04X}",
        sys.frame, sys.cycles, sys.cpu.pc
    )?;
    for address in addresses {
        write!(writer, ",{:02X}", sys.bus.ram[usize::from(*address)])?;
    }
    writeln!(writer)
}

fn dump_memory(
    sys: &System,
    region: DumpRegion,
    offset: usize,
    count: usize,
) -> AnyResult<Vec<u8>> {
    let length = match region {
        DumpRegion::Cpu => 0x1_0000,
        DumpRegion::Ram => sys.bus.ram.len(),
        DumpRegion::Vram => sys.bus.vram.len(),
        DumpRegion::Ext => sys.bus.ext_ram.len(),
        DumpRegion::Internal => sys.bus.bios.internal.len(),
        DumpRegion::Kernel => sys.bus.bios.kernel.len(),
        DumpRegion::Cart1 => sys.bus.carts[0].as_ref().map_or(0, |cart| cart.rom.len()),
        DumpRegion::Cart2 => sys.bus.carts[1].as_ref().map_or(0, |cart| cart.rom.len()),
    };
    let end = offset
        .checked_add(count)
        .filter(|&end| end <= length)
        .ok_or_else(|| {
            format!(
                "dump range 0x{offset:X}..0x{:X} exceeds region size 0x{length:X}",
                offset.saturating_add(count)
            )
        })?;

    let bytes = match region {
        DumpRegion::Cpu => (offset..end)
            .map(|address| sys.cpu.peek_byte(&sys.bus, address as u16))
            .collect(),
        DumpRegion::Ram => sys.bus.ram[offset..end].to_vec(),
        DumpRegion::Vram => sys.bus.vram[offset..end].to_vec(),
        DumpRegion::Ext => sys.bus.ext_ram[offset..end].to_vec(),
        DumpRegion::Internal => sys.bus.bios.internal[offset..end].to_vec(),
        DumpRegion::Kernel => sys.bus.bios.kernel[offset..end].to_vec(),
        DumpRegion::Cart1 | DumpRegion::Cart2 => {
            let slot = usize::from(region == DumpRegion::Cart2);
            let cart = sys.bus.carts[slot]
                .as_ref()
                .ok_or_else(|| format!("cartridge slot {} is empty", slot + 1))?;
            cart.rom[offset..end].to_vec()
        }
    };
    Ok(bytes)
}

/// Sets the pad and stylus from the script; frame numbers are relative to `start`.
fn apply_input(sys: &mut System, start: u64, press: &[Press], taps: &[Tap]) {
    let f = sys.frame - start;
    sys.bus.input.buttons = press
        .iter()
        .filter(|p| f >= p.frame && f - p.frame < p.frames)
        .fold(0, |acc, p| acc | p.buttons);
    sys.bus.input.stylus = taps
        .iter()
        .rev()
        .find(|tap| f >= tap.frame && f - tap.frame < tap.frames)
        .map(|tap| {
            let col = tap.x * gc_core::memory::GRID_COLUMNS as u32 / SCREEN_WIDTH as u32;
            let row = tap.y * gc_core::memory::GRID_ROWS as u32 / SCREEN_HEIGHT as u32;
            (col as u8, row as u8)
        });
}

fn write_trace_line(w: &mut dyn Write, sys: &System, cycles: u64, halted: bool) -> io::Result<()> {
    let cpu = &sys.cpu;
    if halted {
        return writeln!(w, "{cycles:>10}  {:04X}: (halted)", cpu.pc);
    }
    let instr = decode(cpu.last_pc, |a| cpu.peek_byte(&sys.bus, a));
    let regs: String = (0..16).map(|i| format!("{:02X}", cpu.r(i))).collect();
    writeln!(
        w,
        "{cycles:>10}  {:<44} PS0={:02X} PS1={} SP={:04X} R={regs}",
        format_instr(&instr),
        cpu.ps0,
        cpu.flags_string(),
        cpu.sp,
    )
}

fn is_png(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

fn write_ppm(path: &Path, sys: &System, bios_color: bool) -> io::Result<()> {
    let mut f = BufWriter::new(File::create(path)?);
    write!(f, "P6\n{SCREEN_WIDTH} {SCREEN_HEIGHT}\n255\n")?;
    let rgba = sys.framebuffer_rgba_with_bios_color(bios_color);
    let (pixels, remainder) = rgba.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(io::Error::other("RGBA framebuffer has an incomplete pixel"));
    }
    for pixel in pixels {
        f.write_all(&pixel[..3])?;
    }
    f.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_system() -> System {
        let internal = vec![0; gc_core::bios::INTERNAL_SIZE];
        let kernel = vec![0; gc_core::bios::KERNEL_SIZE];
        let mut system = System::new(Bios::from_bytes(&internal, &kernel).unwrap());
        system.bus.ram[0x30] = 0xA5;
        system.bus.vram[0] = 0x5A;
        system.bus.ext_ram[0] = 0xC3;
        system.insert_cart(1, Cart::from_bytes(&vec![0xA6; 0x8000]).unwrap());
        system
    }

    #[test]
    fn parses_stylus_tap_with_default_duration() {
        assert_eq!(
            parse_tap("1200:199:159").unwrap(),
            Tap {
                frame: 1200,
                x: 199,
                y: 159,
                frames: 1
            }
        );
    }

    #[test]
    fn parses_overclock_multipliers() {
        assert_eq!(parse_overclock("1").unwrap(), 100);
        assert_eq!(parse_overclock("1.5x").unwrap(), 150);
        assert_eq!(parse_overclock("2.25X").unwrap(), 225);
        assert_eq!(parse_overclock("250%").unwrap(), 250);
        assert_eq!(parse_overclock(" 4 ").unwrap(), 400);
        assert_eq!(parse_overclock("4.01").unwrap(), 401);
        assert_eq!(parse_overclock("5x").unwrap(), 500);
        assert_eq!(parse_overclock("8x").unwrap(), 800);
        assert_eq!(parse_overclock("800%").unwrap(), 800);
        for bad in ["0.5", "8.01", "9x", "fast", "", "NaN", "inf", "-2"] {
            assert!(parse_overclock(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_out_of_range_stylus_coordinates() {
        assert!(parse_tap("1:200:0").is_err());
        assert!(parse_tap("1:0:160").is_err());
        assert!(parse_tap("1:0:0:2:extra").is_err());
    }

    #[test]
    fn applies_and_releases_stylus_taps_by_frame() {
        let internal = vec![0; gc_core::bios::INTERNAL_SIZE];
        let kernel = vec![0; gc_core::bios::KERNEL_SIZE];
        let mut system = System::new(Bios::from_bytes(&internal, &kernel).unwrap());
        let tap = Tap {
            frame: 0,
            x: 20,
            y: 30,
            frames: 1,
        };

        apply_input(&mut system, 0, &[], &[tap]);
        assert_eq!(system.bus.input.stylus, Some((1, 1)));
        system.frame = 1;
        apply_input(&mut system, 0, &[], &[tap]);
        assert_eq!(system.bus.input.stylus, None);
    }

    #[test]
    fn scripted_frames_count_from_the_starting_frame() {
        let internal = vec![0; gc_core::bios::INTERNAL_SIZE];
        let kernel = vec![0; gc_core::bios::KERNEL_SIZE];
        let mut system = System::new(Bios::from_bytes(&internal, &kernel).unwrap());
        let press = parse_press("2:a:3").unwrap();
        system.frame = 500;
        system.bus.input.buttons = 0xFFF;
        apply_input(&mut system, 500, &[press], &[]);
        assert_eq!(system.bus.input.buttons, 0, "restored input is replaced");
        system.frame = 502;
        apply_input(&mut system, 500, &[press], &[]);
        assert_eq!(system.bus.input.buttons, press.buttons);
        system.frame = 505;
        apply_input(&mut system, 500, &[press], &[]);
        assert_eq!(system.bus.input.buttons, 0);
    }

    #[test]
    fn state_options_parse_on_run_and_trace() {
        let cli = Cli::try_parse_from([
            "gc-cli",
            "run",
            "--load-state",
            "a.gcs",
            "--save-state",
            "b.gcs",
        ])
        .unwrap();
        let Cmd::Run { state, .. } = cli.cmd else {
            panic!("expected run");
        };
        assert_eq!(state.load_state.as_deref(), Some(Path::new("a.gcs")));
        assert_eq!(state.save_state.as_deref(), Some(Path::new("b.gcs")));
        assert!(Cli::try_parse_from(["gc-cli", "trace", "--load-state", "a.gcs"]).is_ok());
        assert!(Cli::try_parse_from(["gc-cli", "state", "a.gcs"]).is_ok());
    }

    #[test]
    fn dump_reads_cpu_and_physical_regions() {
        let system = test_system();
        assert_eq!(
            dump_memory(&system, DumpRegion::Cpu, 0x30, 1).unwrap(),
            [0xA5]
        );
        assert_eq!(
            dump_memory(&system, DumpRegion::Vram, 0, 1).unwrap(),
            [0x5A]
        );
        assert_eq!(dump_memory(&system, DumpRegion::Ext, 0, 1).unwrap(), [0xC3]);
        assert_eq!(
            dump_memory(&system, DumpRegion::Cart2, 0, 1).unwrap(),
            [0xA6]
        );
        assert!(dump_memory(&system, DumpRegion::Ram, 0x3FF, 2).is_err());
        assert!(dump_memory(&system, DumpRegion::Cart1, 0, 1).is_err());
    }

    #[test]
    fn dump_command_parses_regions_and_frame_options() {
        assert!(
            Cli::try_parse_from([
                "gc-cli",
                "dump",
                "--region",
                "vram",
                "--offset",
                "10",
                "--count",
                "32",
                "--frames",
                "4",
                "--cart2",
                "second.tgc"
            ])
            .is_ok()
        );
        assert!(Cli::try_parse_from(["gc-cli", "dump", "--region", "unknown"]).is_err());
    }

    #[test]
    fn parses_ram_trace_addresses_and_ranges() {
        assert_eq!(
            parse_ram_addresses("E1-E3,FC").unwrap(),
            [0xE1, 0xE2, 0xE3, 0xFC]
        );
        for invalid in ["", "400", "3FF-400", "E3-E1", "E1,E1"] {
            assert!(parse_ram_addresses(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn ram_trace_writes_csv_header_and_values() {
        let mut system = test_system();
        system.bus.ram[0xE1] = 0xA5;
        let addresses = [0xE1];
        let mut csv = Vec::new();
        write_ram_trace_header(&mut csv, &addresses).unwrap();
        write_ram_trace_row(&mut csv, 1, &system, &addresses).unwrap();
        assert_eq!(
            String::from_utf8(csv).unwrap(),
            format!(
                "loop,frame,cycles,pc,ram_E1\n1,0,0,{:04X},A5\n",
                system.cpu.pc
            )
        );
    }

    #[test]
    fn ram_trace_command_accepts_state_and_scripted_input() {
        assert!(
            Cli::try_parse_from([
                "gc-cli",
                "ram-trace",
                "--cart",
                "sonic.tgc",
                "--load-state",
                "gameplay.gcs",
                "--addresses",
                "E1-EF,FC-FF",
                "--press",
                "10:right:30",
                "--out",
                "trace.csv",
            ])
            .is_ok()
        );
    }

    #[test]
    fn audio_profile_counts_register_values_and_direct_dac_intervals() {
        let mut profile = AudioProfile::default();
        profile.registers[regs::SGC as usize].observe(0x81);
        profile.registers[regs::SGC as usize].observe(0x82);
        assert_eq!(profile.registers[regs::SGC as usize].writes, 2);
        assert_eq!(profile.registers[regs::SGC as usize].distinct_values(), 2);

        let mut ram = [0; gc_core::memory::RAM_SIZE];
        ram[regs::SGC as usize] = 0x88;
        profile.observe_write(
            AudioWrite {
                addr: regs::SGDA,
                value: 0x40,
                cycle: 100,
                pc: 0x1234,
                code_source: "Cart1".to_owned(),
                code_offset: 0x1234,
                rr2_source: "Cart1".to_owned(),
                rr2_offset: 0x3456,
            },
            &ram,
        );
        profile.observe_write(
            AudioWrite {
                addr: regs::SGDA,
                value: 0x80,
                cycle: 200,
                pc: 0x1234,
                code_source: "Cart1".to_owned(),
                code_offset: 0x1234,
                rr2_source: "Cart1".to_owned(),
                rr2_offset: 0x3457,
            },
            &ram,
        );
        assert_eq!(profile.direct_dac_writes, 2);
        assert_eq!(profile.dac_interval_count, 1);
        assert_eq!(profile.dac_interval_total, 100);
        assert_eq!(profile.dac_interval_min, Some(100));
        assert_eq!(profile.dac_interval_max, Some(100));

        let mut writer = DacWriterStats::default();
        for (pointer, value) in [(100, 0x11), (100, 0x22), (101, 0x22), (105, 0xFF)] {
            writer.observe(pointer, value);
        }
        assert_eq!(writer.same_pointer, 1);
        assert_eq!(writer.next_byte_pointer, 1);
        assert_eq!(writer.other_pointer, 1);
        assert_eq!(writer.source_min, Some(100));
        assert_eq!(writer.source_max, Some(105));
        assert_eq!(writer.output_min, Some(0x11));
        assert_eq!(writer.output_max, Some(0xFF));
        assert_eq!(
            writer
                .output_values
                .iter()
                .map(|bits| bits.count_ones())
                .sum::<u32>(),
            3
        );
    }

    #[test]
    fn audio_profile_command_parses_scene_inputs() {
        let cli = Cli::try_parse_from([
            "gc-cli",
            "audio-profile",
            "--cart",
            "game.tgc",
            "--frames",
            "2400",
            "--from-frame",
            "1200",
            "--tap",
            "1200:30:40:60",
            "--press",
            "1800:a:5",
        ])
        .unwrap();
        let Cmd::AudioProfile {
            cart,
            frames,
            from_frame,
            press,
            tap,
            ..
        } = cli.cmd
        else {
            panic!("expected audio-profile");
        };
        assert_eq!(cart, PathBuf::from("game.tgc"));
        assert_eq!(frames, 2400);
        assert_eq!(from_frame, 1200);
        assert_eq!(press.len(), 1);
        assert_eq!(tap.len(), 1);
    }
}
