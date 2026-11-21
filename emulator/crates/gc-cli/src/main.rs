//! Command-line tools for the Game.com core: ROM inspection, disassembly,
//! headless runs and instruction traces (for diffing against MAME).

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use gc_core::cpu::{decode, format_instr};
use gc_core::crc32::crc32;
use gc_core::system::{PENS, SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{Bios, Cart, StopReason, System, savestate};

#[derive(Parser)]
#[command(version, about = "Tiger Game.com emulator tools")]
struct Cli {
    /// Directory containing the BIOS (and usually carts). Defaults to $GC_ROM_DIR.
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
        /// Number of frames to run, counted from the start (power-on or --load-state).
        #[arg(long, default_value_t = 60)]
        frames: u64,
        /// Write the final frame as a binary PPM image.
        #[arg(long)]
        screenshot: Option<PathBuf>,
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

type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let cli = Cli::parse();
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
    let mut sys = System::new(load_bios(dir)?);
    for (slot, path) in carts.iter().enumerate() {
        if let Some(path) = path {
            let cart = Cart::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
            sys.insert_cart(slot, cart);
        }
    }
    if let Some(path) = &state.load_state {
        let data = savestate::read_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        sys.load_state(&data)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!(
            "loaded state {} (frame {}, pc {:04X})",
            path.display(),
            sys.frame,
            sys.cpu.pc
        );
    }
    let start = sys.frame;
    Ok((sys, start))
}

fn finish_state(sys: &System, state: &StateArgs) -> AnyResult<()> {
    if let Some(path) = &state.save_state {
        savestate::write_file(path, &sys.save_state())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!("saved state {} (frame {})", path.display(), sys.frame);
    }
    Ok(())
}

fn run(cli: Cli) -> AnyResult<()> {
    match cli.cmd {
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
            frames,
            screenshot,
            audio,
            breakpoints,
            press,
            tap,
            state,
        } => {
            let (mut sys, start) = start_system(&cli.roms, &cart, &state)?;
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
            if let Some(path) = screenshot {
                write_ppm(&path, &sys)?;
                println!("wrote {}", path.display());
            }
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
    }
    Ok(())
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

fn write_ppm(path: &Path, sys: &System) -> io::Result<()> {
    let mut f = BufWriter::new(File::create(path)?);
    write!(f, "P6\n{SCREEN_WIDTH} {SCREEN_HEIGHT}\n255\n")?;
    for &pen in sys.framebuffer.iter() {
        f.write_all(&PENS[pen as usize])?;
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
}
