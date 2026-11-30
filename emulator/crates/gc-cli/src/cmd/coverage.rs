//! `coverage`: which kernel (external BIOS) code runs, and how other code
//! enters and leaves it.
//!
//! Every executed instruction is attributed to where its bytes live: the
//! internal BIOS, a kernel ROM offset, a cartridge ROM offset or RAM. The
//! report lists each kernel entry point reached from outside the kernel
//! (with the instruction that got there) and each exit from the kernel into
//! cartridge or RAM code. `--map` accumulates a 256 KiB byte map of executed
//! kernel instruction starts, so maps from several runs can be merged.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use gc_core::System;
use gc_core::cpu::format_instr;
use gc_core::memory::{Bank, BankSource};

use crate::args::{AnyResult, Press, StateArgs, Tap, parse_press, parse_tap};
use crate::harness::{apply_input, finish_state, start_system_with_carts};

const KERNEL_SIZE: usize = 0x40000;
/// Kernel offset of the system-call gate (`jmp $3D90` at CPU $20F1); the
/// call number is in r7.
pub(crate) const SYSCALL_GATE: u32 = 0x040F1;

#[derive(clap::Args)]
pub struct CoverageArgs {
    #[arg(long)]
    pub cart: Option<PathBuf>,
    #[arg(long)]
    pub cart2: Option<PathBuf>,
    /// Vblanks to run, counted from the start or loaded state.
    #[arg(long, default_value_t = 3_600)]
    pub frames: u64,
    /// Scripted input, as for `run`.
    #[arg(long, value_parser = parse_press)]
    pub press: Vec<Press>,
    /// Scripted stylus taps, as for `run`.
    #[arg(long, value_parser = parse_tap)]
    pub tap: Vec<Tap>,
    /// Accumulate executed kernel instruction starts into this 256 KiB map
    /// (one byte per kernel offset, non-zero = executed). An existing map is
    /// merged, not replaced.
    #[arg(long, value_name = "FILE")]
    pub map: Option<PathBuf>,
    /// Accumulate kernel ROM bytes read as data (not instruction bytes) into
    /// this 256 KiB map: bit 0 BIOS code, bit 1 interrupt handler, bit 2
    /// system call, bit 3 cart code. Merged with an existing map.
    #[arg(long, value_name = "FILE")]
    pub data_map: Option<PathBuf>,
    /// Log r0-r15 each time this kernel offset (hex) executes, e.g. a
    /// routine entry, to list the arguments it is called with (repeatable).
    #[arg(long, value_parser = crate::args::parse_hex)]
    pub watch: Vec<u32>,
    /// Write the report here instead of stdout.
    #[arg(long, short)]
    pub out: Option<PathBuf>,
    #[command(flatten)]
    pub state: StateArgs,
}

/// Where an instruction's bytes come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Loc {
    Ram(u16),
    Internal(u16),
    Kernel(u32),
    Cart(usize, u32),
}

impl Loc {
    pub(crate) fn of(banks: &[Bank; 4], pc: u16) -> Loc {
        match pc {
            0x1000..=0x1FFF => Loc::Internal(pc),
            0x2000..=0x9FFF => {
                let bank = banks[usize::from((pc - 0x2000) >> 13)];
                let off = bank.offset + u32::from(pc & 0x1FFF);
                match bank.source {
                    BankSource::Kernel => Loc::Kernel(off),
                    BankSource::Cart(slot) => Loc::Cart(slot, off),
                }
            }
            _ => Loc::Ram(pc),
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            Loc::Ram(a) => format!("ram:{a:04X}"),
            Loc::Internal(a) => format!("int:{a:04X}"),
            Loc::Kernel(o) => format!("k:{o:05X}"),
            Loc::Cart(s, o) => format!("cart{}:{o:06X}", s + 1),
        }
    }

    fn is_kernel(self) -> bool {
        matches!(self, Loc::Kernel(_))
    }

    /// Code that belongs to the BIOS: kernel or internal ROM.
    fn is_bios(self) -> bool {
        matches!(self, Loc::Kernel(_) | Loc::Internal(_))
    }
}

#[derive(Default)]
struct Edge {
    count: u64,
    first_frame: u64,
    /// Source location and instruction text of the first occurrence.
    via: String,
    sources: BTreeMap<String, u64>,
}

pub fn run(roms: &Option<PathBuf>, args: CoverageArgs) -> AnyResult<()> {
    let CoverageArgs {
        cart,
        cart2,
        frames,
        press,
        tap,
        map,
        data_map,
        watch,
        out,
        state,
    } = args;
    let (mut sys, start) = start_system_with_carts(roms, [cart, cart2], &state)?;
    let mut executed = vec![0u8; KERNEL_SIZE];
    // Kernel entries from non-BIOS code, keyed by (CPU address, kernel offset).
    let mut entries: BTreeMap<(u16, u32), Edge> = BTreeMap::new();
    // Kernel exits into non-BIOS code, keyed by target.
    let mut exits: BTreeMap<String, Edge> = BTreeMap::new();
    let mut irq_targets: BTreeMap<String, Edge> = BTreeMap::new();
    // Previous instruction: where it lived, its address and the banks then.
    let mut prev: Option<(Loc, u16, [Bank; 4])> = None;
    let mut steps_in = [0u64; 4];
    // System calls by number: count, first frame, callers by kind.
    let mut syscalls: BTreeMap<u8, Edge> = BTreeMap::new();
    let mut prints: BTreeMap<u8, Footprint> = BTreeMap::new();
    // The syscall in progress and the interrupt depth it was made at.
    let mut current: Option<(u8, u32)> = None;
    let mut irq_depth = 0u32;
    sys.set_write_watches(vec![(0, 0xFFFF)]);
    sys.bus_mut().log_all_writes = true;
    sys.set_colour_tracking(true);
    sys.set_source_blit_log(true);
    sys.bus_mut().kernel_reads = Some(Vec::new());
    let mut data_reads = vec![0u8; KERNEL_SIZE];
    // (offset, registers) -> count, first frame.
    let mut watched: BTreeMap<(u32, [u8; 16]), Edge> = BTreeMap::new();
    // Kernel ROM rectangles read by DMA: (16 KiB sheet, x, y, w, h) -> context.
    let mut blits: BTreeMap<(usize, u8, u8, u16, u16), Edge> = BTreeMap::new();
    // Steps a kernel bank was mapped while code ran from elsewhere: (bank, context).
    let mut mapped: BTreeMap<(u8, Ctx), u64> = BTreeMap::new();
    while sys.frame() - start < frames {
        apply_input(&mut sys, start, &press, &tap);
        // The instruction executes under the banks in force before the step
        // (an interrupt entry does not remap).
        let banks = sys.bus().banks;
        let info = sys.step();
        let _ = sys.take_watch_hit();
        let writes = std::mem::take(&mut sys.bus_mut().write_hits);
        if info.took_interrupt.is_some() {
            irq_depth += 1;
        }
        if info.halted {
            if let Some((n, d)) = current
                && d == irq_depth
            {
                prints.entry(n).or_default().halts += 1;
            }
            continue;
        }
        let at = sys.cpu().last_pc;
        let loc = Loc::of(&banks, at);
        let ctx = match current {
            Some((n, d)) if d == irq_depth => Ctx::Syscall(n),
            _ if irq_depth > 0 => Ctx::Irq,
            _ if loc.is_bios() => Ctx::Bios,
            _ => Ctx::Cart,
        };
        for blit in sys.take_source_blits() {
            if blit.source != gc_core::provenance::TagSource::Kernel {
                continue;
            }
            let key = (blit.bank_base >> 14, blit.x, blit.y, blit.width, blit.height);
            let e = blits.entry(key).or_default();
            if e.count == 0 {
                e.first_frame = sys.frame() - start;
            }
            e.count += 1;
            *e.sources.entry(ctx.to_string()).or_default() += 1;
        }
        let reads = sys.bus_mut().kernel_reads.as_mut().map(std::mem::take).unwrap_or_default();
        if !reads.is_empty() {
            // Skip the executing instruction's own bytes.
            let own = match loc {
                Loc::Kernel(o) => {
                    let saved = std::mem::replace(&mut sys.bus_mut().banks, banks);
                    let len = sys.cpu().decode_at(sys.bus(), at).len as u32;
                    sys.bus_mut().banks = saved;
                    o..o + len
                }
                _ => 0..0,
            };
            let bit = match ctx {
                Ctx::Bios => 1,
                Ctx::Irq => 2,
                Ctx::Syscall(_) => 4,
                Ctx::Cart => 8,
            };
            for off in reads {
                if !own.contains(&off) {
                    data_reads[off as usize] |= bit;
                }
            }
        }
        let code_bank = match loc {
            Loc::Kernel(o) => Some((o >> 13) as u8),
            _ => None,
        };
        for bank in &banks[1..] {
            if bank.source == BankSource::Kernel {
                let b = (bank.offset >> 13) as u8;
                if Some(b) != code_bank && !(1..=5).contains(&b) {
                    *mapped.entry((b, ctx)).or_default() += 1;
                }
            }
        }
        let opcode = {
            let saved = std::mem::replace(&mut sys.bus_mut().banks, banks);
            let b = sys.cpu().peek_byte(sys.bus(), at);
            sys.bus_mut().banks = saved;
            b
        };
        if let Some((n, d)) = current {
            if !loc.is_bios() && d == irq_depth {
                current = None;
            } else if d == irq_depth {
                let fp = prints.entry(n).or_default();
                fp.steps += 1;
                for hit in &writes {
                    fp.record(hit.addr);
                }
            }
        }
        if opcode == 0xF9 {
            irq_depth = irq_depth.saturating_sub(1);
        }
        steps_in[match loc {
            Loc::Ram(_) => 0,
            Loc::Internal(_) => 1,
            Loc::Kernel(_) => 2,
            Loc::Cart(..) => 3,
        }] += 1;
        let frame = sys.frame() - start;
        if let Loc::Kernel(o) = loc {
            executed[o as usize] = 1;
            if watch.contains(&o) {
                // Registers as they were on reaching the instruction: the
                // watched offset should be a routine's first instruction,
                // which normally leaves r8-r15 alone.
                let regs: [u8; 16] = std::array::from_fn(|i| sys.cpu().r(i as u8));
                let e = watched.entry((o, regs)).or_default();
                if e.count == 0 {
                    e.first_frame = sys.frame() - start;
                }
                e.count += 1;
                *e.sources.entry(ctx.to_string()).or_default() += 1;
            }
            if o == SYSCALL_GATE {
                let n = sys.cpu().r(7);
                current = Some((n, irq_depth));
                prints.entry(n).or_default().calls += 1;
                let e = syscalls.entry(n).or_default();
                if e.count == 0 {
                    e.first_frame = frame;
                }
                e.count += 1;
                if let Some((ploc, ..)) = prev {
                    *e.sources.entry(source_name(ploc)).or_default() += 1;
                }
            }
        }
        if let Some(v) = info.took_interrupt {
            irq_targets.entry(format!("vec {v:04X}")).or_default().count += 1;
        }
        if let Some((ploc, pat, pbanks)) = prev {
            let entering = loc.is_kernel() && !ploc.is_bios();
            let leaving = !loc.is_bios() && ploc.is_kernel();
            if entering || leaving {
                let e = if let (true, Loc::Kernel(o)) = (entering, loc) {
                    entries.entry((at, o)).or_default()
                } else {
                    exits.entry(format!("{} ({at:04X})", loc.label())).or_default()
                };
                if e.count == 0 {
                    e.first_frame = frame;
                    e.via = format!("{} {}", ploc.label(), describe(&mut sys, pat, pbanks));
                }
                e.count += 1;
                *e.sources.entry(source_name(ploc)).or_default() += 1;
            }
        }
        prev = Some((loc, at, banks));
    }

    let mut w: Box<dyn Write> = match &out {
        Some(p) => Box::new(BufWriter::new(fs::File::create(p)?)),
        None => Box::new(BufWriter::new(io::stdout().lock())),
    };
    let total: u64 = steps_in.iter().sum();
    let pct = |n: u64| 100.0 * n as f64 / total.max(1) as f64;
    writeln!(
        w,
        "# steps {total}: ram {:.1}%  internal {:.1}%  kernel {:.1}%  cart {:.1}%",
        pct(steps_in[0]),
        pct(steps_in[1]),
        pct(steps_in[2]),
        pct(steps_in[3])
    )?;
    writeln!(w, "# kernel instruction starts executed by bank (8 KiB):")?;
    let per_bank: Vec<String> = executed
        .chunks(0x2000)
        .enumerate()
        .filter_map(|(b, c)| {
            let n = c.iter().filter(|&&x| x != 0).count();
            (n > 0).then(|| format!("{b:02X}:{n}"))
        })
        .collect();
    writeln!(w, "#   {}", per_bank.join(" "))?;
    writeln!(w, "# interrupts taken: {}", {
        let v: Vec<String> = irq_targets
            .iter()
            .map(|(k, e)| format!("{k} x{}", e.count))
            .collect();
        v.join(", ")
    })?;
    writeln!(w, "\n[syscalls]  number count first-frame from")?;
    for (n, e) in &syscalls {
        let src: Vec<String> = e.sources.iter().map(|(s, n)| format!("{s}x{n}")).collect();
        writeln!(w, "sys{n:02X} {:>9} {:>6} {}", e.count, e.first_frame, src.join(","))?;
    }
    writeln!(w, "
[footprint]  number avg-steps halts  hw-regs | ram-writes")?;
    for (n, f) in &prints {
        let regs: Vec<String> = f.regs.iter().map(|&r| reg_name(r)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        writeln!(
            w,
            "sys{n:02X} {:>7} {:>6}  {} | {}{}{}",
            f.steps / f.calls.max(1),
            f.halts,
            regs.join(","),
            ranges(&f.ram),
            if f.vram > 0 { format!(" vram:{}", f.vram) } else { String::new() },
            if f.ext > 0 { format!(" ext:{}", f.ext) } else { String::new() },
        )?;
    }
    writeln!(w, "\n[blits]  sheet x y w h count first-frame contexts")?;
    for ((sheet, x, y, bw, bh), e) in &blits {
        let src: Vec<String> = e.sources.iter().map(|(s, n)| format!("{s}x{n}")).collect();
        writeln!(
            w,
            "{sheet:X} {x:3} {y:3} {bw:3} {bh:3} {:>7} {:>6} {}",
            e.count,
            e.first_frame,
            src.join(",")
        )?;
    }
    writeln!(w, "\n[data-banks]  bank context steps-mapped (MMU2-4, excluding code banks 1-5)")?;
    for ((b, c), n) in &mapped {
        writeln!(w, "{b:02X} {c} {n}")?;
    }
    writeln!(w, "\n[watch]  offset r0..r15 count first-frame contexts")?;
    for ((o, regs), e) in &watched {
        let r: String = regs.iter().map(|b| format!("{b:02X}")).collect();
        let src: Vec<String> = e.sources.iter().map(|(s, n)| format!("{s}x{n}")).collect();
        writeln!(w, "{o:05X} {r} {:>6} {:>6} {}", e.count, e.first_frame, src.join(","))?;
    }
    writeln!(w, "\n[entries]  cpu-addr kernel-off count first-frame from  (first via)")?;
    for ((addr, off), e) in &entries {
        let src: Vec<String> = e.sources.iter().map(|(s, n)| format!("{s}x{n}")).collect();
        writeln!(
            w,
            "{addr:04X} k:{off:05X} {:>8} {:>6} {:<14} ({})",
            e.count,
            e.first_frame,
            src.join(","),
            e.via
        )?;
    }
    writeln!(w, "\n[exits]  target count first-frame  (first via)")?;
    for (k, e) in &exits {
        writeln!(w, "{k:<24} {:>8} {:>6}  ({})", e.count, e.first_frame, e.via)?;
    }
    w.flush()?;
    drop(w);

    if let Some(path) = data_map {
        let mut merged = fs::read(&path).unwrap_or_default();
        merged.resize(KERNEL_SIZE, 0);
        for (m, e) in merged.iter_mut().zip(&data_reads) {
            *m |= e;
        }
        fs::write(&path, &merged)?;
    }
    if let Some(path) = map {
        let mut merged = fs::read(&path).unwrap_or_default();
        merged.resize(KERNEL_SIZE, 0);
        for (m, e) in merged.iter_mut().zip(&executed) {
            *m |= e;
        }
        fs::write(&path, &merged)?;
    }
    finish_state(&sys, &state)?;
    Ok(())
}

/// Disassembles the instruction at `at` as it was mapped under `banks`.
fn describe(sys: &mut System, at: u16, banks: [Bank; 4]) -> String {
    let saved = std::mem::replace(&mut sys.bus_mut().banks, banks);
    let instr = sys.cpu().decode_at(sys.bus(), at);
    sys.bus_mut().banks = saved;
    format_instr(&instr).trim().to_owned()
}

/// What was running when something happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Ctx {
    Syscall(u8),
    Irq,
    Bios,
    Cart,
}

impl std::fmt::Display for Ctx {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Ctx::Syscall(n) => write!(f, "sys{n:02X}"),
            Ctx::Irq => f.write_str("irq"),
            Ctx::Bios => f.write_str("bios"),
            Ctx::Cart => f.write_str("cart"),
        }
    }
}

/// What one system call touched, summed over all its calls.
#[derive(Default)]
struct Footprint {
    calls: u64,
    steps: u64,
    halts: u64,
    regs: std::collections::BTreeSet<u8>,
    ram: std::collections::BTreeSet<u16>,
    vram: u64,
    ext: u64,
}

impl Footprint {
    fn record(&mut self, addr: u16) {
        match addr {
            0x10..=0x7F => {
                self.regs.insert(addr as u8);
            }
            0x80..=0x3FF => {
                self.ram.insert(addr);
            }
            0xA000..=0xDFFF => self.vram += 1,
            0xE000..=0xFFFF => self.ext += 1,
            _ => {}
        }
    }
}

/// Collapses addresses into `lo-hi` ranges.
fn ranges(set: &std::collections::BTreeSet<u16>) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut it = set.iter().copied().peekable();
    while let Some(lo) = it.next() {
        let mut hi = lo;
        while it.peek() == Some(&(hi + 1)) {
            hi = it.next().unwrap();
        }
        out.push(if lo == hi { format!("{lo:03X}") } else { format!("{lo:03X}-{hi:03X}") });
    }
    out.join(",")
}

fn reg_name(r: u8) -> String {
    const NAMES: &[(u8, &str)] = &[
        (0x10, "IE0"), (0x11, "IE1"), (0x12, "IR0"), (0x13, "IR1"), (0x14, "P0"), (0x15, "P1"),
        (0x16, "P2"), (0x17, "P3"), (0x19, "SYS"), (0x1A, "CKC"), (0x1C, "SPH"), (0x1D, "SPL"),
        (0x1E, "PS0"), (0x1F, "PS1"), (0x20, "P0C"), (0x21, "P1C"), (0x22, "P2C"), (0x23, "P3C"),
        (0x24, "MMU0"), (0x25, "MMU1"), (0x26, "MMU2"), (0x27, "MMU3"), (0x28, "MMU4"),
        (0x2B, "URTT"), (0x2C, "URTR"), (0x2D, "URTS"), (0x2E, "URTC"), (0x30, "LCDC"),
        (0x31, "LCH"), (0x32, "LCV"), (0x34, "DMC"), (0x35, "DMX1"), (0x36, "DMY1"),
        (0x37, "DMDX"), (0x38, "DMDY"), (0x39, "DMX2"), (0x3A, "DMY2"), (0x3B, "DMPL"),
        (0x3C, "DMBR"), (0x3D, "DMVP"), (0x40, "SGC"), (0x42, "SG0L"), (0x44, "SG1L"),
        (0x46, "SG0TH"), (0x47, "SG0TL"), (0x48, "SG1TH"), (0x49, "SG1TL"), (0x4A, "SG2L"),
        (0x4C, "SG2TH"), (0x4D, "SG2TL"), (0x4E, "SGDA"), (0x50, "TM0C"), (0x51, "TM0D"),
        (0x52, "TM1C"), (0x53, "TM1D"), (0x54, "CLKT"), (0x5E, "WDT"), (0x5F, "WDTC"),
    ];
    match NAMES.iter().find(|(a, _)| *a == r) {
        Some((_, n)) => (*n).to_owned(),
        None if (0x60..0x70).contains(&r) => "SG0W".into(),
        None if (0x70..0x80).contains(&r) => "SG1W".into(),
        None => format!("R{r:02X}"),
    }
}

fn source_name(loc: Loc) -> String {
    match loc {
        Loc::Ram(_) => "ram".into(),
        Loc::Internal(_) => "int".into(),
        Loc::Kernel(_) => "k".into(),
        Loc::Cart(s, _) => format!("cart{}", s + 1),
    }
}
