//! `profile`: where the emulated CPU spends its time, reported from
//! [`gc_core::profiler`] (see there for how cycles are attributed).

use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use gc_core::System;
use gc_core::cpu::disasm;
use gc_core::regs;
use gc_core::system::REFRESH_UHZ;
use gc_core::profiler::{Key, Profiler, Symbols};

use crate::args::{AnyResult, Press, StateArgs, Tap, parse_press, parse_tap};
use crate::QUIET;
use crate::harness::{apply_input, finish_state, rom_dir, start_system_with_carts};

#[derive(clap::Args)]
pub struct ProfileArgs {
    #[arg(long)]
    pub cart: Option<PathBuf>,
    #[arg(long)]
    pub cart2: Option<PathBuf>,
    /// Vblanks to profile, after any skipped ones.
    #[arg(long, default_value_t = 600)]
    pub frames: u64,
    /// Run this many vblanks first without counting (skip boot and menus).
    #[arg(long, default_value_t = 0)]
    pub skip: u64,
    /// Scripted input, as for `run`.
    #[arg(long, value_parser = parse_press)]
    pub press: Vec<Press>,
    /// Scripted stylus taps, as for `run`.
    #[arg(long, value_parser = parse_tap)]
    pub tap: Vec<Tap>,
    /// Symbol file (repeatable): `BB:AAAA name` (cart bank, as `gcs` writes),
    /// `--:AAAA name` (RAM or internal ROM), or a location as the report
    /// prints it (`k:05ABC name`, `cart1:040123 name`, `int:1234 name`).
    /// `<cart>.sym` is loaded automatically when present.
    #[arg(long, value_name = "FILE")]
    pub symbols: Vec<PathBuf>,
    /// Rows in each report table.
    #[arg(long, default_value_t = 25)]
    pub top: usize,
    /// Write folded stacks (`a;b;c cycles`) for speedscope or inferno.
    #[arg(long, value_name = "FILE")]
    pub folded: Option<PathBuf>,
    /// Write the report here instead of stdout.
    #[arg(long, short)]
    pub out: Option<PathBuf>,
    /// Profile every cartridge in the ROM dir (with `smoke`'s default input
    /// unless --press/--tap are given) and print one summary row each.
    /// `--skip` defaults to 2400 here, past the BIOS menu and title screens.
    #[arg(long, conflicts_with_all = ["cart", "cart2", "folded"])]
    pub all_carts: bool,
    #[command(flatten)]
    pub state: StateArgs,
}

/// LCD page flips (LCDC bit 6 differing between vblanks): one per game update in games that
/// double-buffer.
#[derive(Default)]
pub struct Flips {
    /// Counted vblanks between consecutive flips.
    pub gaps: Vec<u64>,
    pub count: u64,
    last: Option<u64>,
}

impl Flips {
    fn note(&mut self, frame: u64) {
        self.count += 1;
        if let Some(prev) = self.last {
            self.gaps.push(frame - prev);
        }
        self.last = Some(frame);
    }

    /// Flips per second at the LCD refresh rate.
    pub fn rate(&self, frames: u64) -> f64 {
        self.count as f64 * REFRESH_UHZ as f64 / 1e6 / frames.max(1) as f64
    }

    /// The most common number of vblanks per update (the game's pacing).
    pub fn pace(&self) -> Option<u64> {
        let mut hist = std::collections::BTreeMap::<u64, usize>::new();
        for &g in &self.gaps {
            *hist.entry(g).or_default() += 1;
        }
        hist.into_iter()
            .max_by_key(|&(g, n)| (n, std::cmp::Reverse(g)))
            .map(|(g, _)| g)
    }

    /// Updates that took longer than the game's usual pace (dropped frames).
    pub fn late(&self) -> usize {
        self.pace()
            .map_or(0, |p| self.gaps.iter().filter(|&&g| g > p).count())
    }

    /// `1:40 2:250 3:9 4+:2`: counts of vblanks per update.
    fn histogram(&self) -> String {
        let mut buckets = [0usize; 4];
        for &g in &self.gaps {
            buckets[(g.clamp(1, 4) - 1) as usize] += 1;
        }
        ["1", "2", "3", "4+"]
            .iter()
            .zip(buckets)
            .filter(|(_, n)| *n > 0)
            .map(|(l, n)| format!("{l}:{n}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Runs `sys` for `skip + frames` vblanks with the profiler counting only the
/// last `frames`, and returns the page flips seen while counting.
fn profile_run(
    sys: &mut System,
    start: u64,
    skip: u64,
    frames: u64,
    press: &[Press],
    tap: &[Tap],
) -> Flips {
    sys.set_profiling(true);
    let mut flips = Flips::default();
    let mut page = sys.bus().reg(regs::LCDC) & 0x40;
    while sys.frame() - start < skip + frames {
        apply_input(sys, start, press, tap);
        let counting = sys.frame() - start >= skip;
        sys.profiler_mut().expect("profiling").set_counting(counting);
        let frame = sys.frame();
        sys.step();
        if sys.frame() == frame {
            continue;
        }
        // Compare the page shown at each vblank: some games toggle the bit
        // several times within a frame.
        let now = sys.bus().reg(regs::LCDC) & 0x40;
        if now != page {
            page = now;
            if counting {
                flips.note(sys.frame() - start - skip);
            }
        }
    }
    flips
}

pub fn run(roms: &Option<PathBuf>, args: ProfileArgs) -> AnyResult<()> {
    if args.all_carts {
        return all_carts(roms, args);
    }
    let ProfileArgs {
        cart, cart2, frames, skip, press, tap, symbols, top, folded, out, state, ..
    } = args;
    let mut syms = Symbols::default();
    // A fixture supplies the cart itself (its state is cached, so resolving
    // it here costs little).
    let sym_cart = match &state.fixture {
        Some(name) => crate::fixture::prepare(roms, name)?.cart,
        None => cart.clone(),
    };
    if let Some(sym) = sym_cart.map(|c| c.with_extension("sym"))
        && sym.is_file()
    {
        syms.load_file(&sym)?;
    }
    for path in &symbols {
        syms.load_file(path)?;
    }
    let (mut sys, start) = start_system_with_carts(roms, [cart, cart2], &state)?;
    let flips = profile_run(&mut sys, start, skip, frames, &press, &tap);

    let mut w: Box<dyn Write> = match &out {
        Some(p) => Box::new(BufWriter::new(fs::File::create(p)?)),
        None => Box::new(BufWriter::new(io::stdout().lock())),
    };
    report(&mut w, &mut sys, &syms, top, &flips)?;
    w.flush()?;
    drop(w);
    if let Some(path) = folded {
        let mut f = BufWriter::new(fs::File::create(&path)?);
        for (stack, cycles) in sys.profiler().expect("profiling").folded(&syms) {
            writeln!(f, "{stack} {cycles}")?;
        }
        f.flush()?;
    }
    finish_state(&sys, &state)?;
    Ok(())
}

fn report(
    w: &mut dyn Write,
    sys: &mut System,
    syms: &Symbols,
    top: usize,
    flips: &Flips,
) -> io::Result<()> {
    let prof: &Profiler = sys.profiler().expect("profiling");
    let total = prof.total_cycles().max(1);
    let pct = |n: u64| 100.0 * n as f64 / total as f64;
    let s = prof.frame_summary();
    writeln!(
        w,
        "# {} frames, {} cycles: running {:.1}%, halted {:.1}%, in interrupts {:.1}%",
        s.frames,
        prof.total_cycles(),
        pct(prof.total_cycles() - prof.idle_cycles()),
        pct(prof.idle_cycles()),
        pct(prof.irq_cycles())
    )?;
    writeln!(
        w,
        "# running per frame: avg {:.1}% min {:.1}% max {:.1}%; {} frames never halted\n\
         # (a busy-wait loop counts as running: look for it in [hot])",
        100.0 * s.avg,
        100.0 * s.min,
        100.0 * s.max,
        s.never_halted
    )?;
    match flips.pace() {
        Some(pace) => writeln!(
            w,
            "# page flips: {} ({:.1}/s); vblanks per update {} (usual {pace}, {} late)",
            flips.count,
            flips.rate(s.frames),
            flips.histogram(),
            flips.late()
        )?,
        None => writeln!(w, "# page flips: {}", flips.count)?,
    }
    if prof.discontinuities() > 0 {
        writeln!(w, "# stack switches seen: {} (callers above them are lost)", prof.discontinuities())?;
    }

    let routines = prof.routines();
    let mut rows: Vec<_> = routines.iter().collect();
    // Ties break on the routine, so the same run always prints the same report.
    rows.sort_by(|a, b| {
        (b.1.self_cycles, b.1.incl_cycles, a.0).cmp(&(a.1.self_cycles, a.1.incl_cycles, b.0))
    });
    writeln!(w, "\n[self]  self%  incl%     calls  routine")?;
    for (k, r) in rows.iter().take(top) {
        writeln!(
            w,
            "{:>13.1} {:>6.1} {:>9}  {}",
            pct(r.self_cycles),
            pct(r.incl_cycles),
            r.calls,
            syms.key(**k)
        )?;
    }
    rows.retain(|(k, _)| !matches!(k, Key::Top | Key::Halt));
    rows.sort_by(|a, b| {
        (b.1.incl_cycles, b.1.self_cycles, a.0).cmp(&(a.1.incl_cycles, a.1.self_cycles, b.0))
    });
    writeln!(w, "\n[inclusive]  incl%  self%     calls  routine")?;
    for (k, r) in rows.iter().take(top) {
        writeln!(
            w,
            "{:>18.1} {:>6.1} {:>9}  {}",
            pct(r.incl_cycles),
            pct(r.self_cycles),
            r.calls,
            syms.key(**k)
        )?;
    }

    let mut hot: Vec<_> = prof.hot_spots().map(|(loc, h)| (loc, *h)).collect();
    hot.sort_by_key(|&(loc, h)| (std::cmp::Reverse(h.cycles), loc));
    hot.truncate(top);
    writeln!(w, "\n[hot]  cycles%     count  location             instruction           in")?;
    for (loc, h) in hot {
        let text = disasm(&sys.decode_with_banks(h.pc, h.banks));
        // A symbol near the instruction, else the routine that ran it.
        let name = syms.named(loc).unwrap_or_else(|| syms.key(h.routine));
        writeln!(
            w,
            "{:>13.1} {:>9}  {:<19} {:<21} {}",
            100.0 * h.cycles as f64 / total as f64,
            h.count,
            format!("{} {:04X}", loc.label(), h.pc),
            text,
            name,
        )?;
    }
    Ok(())
}

/// One row per cartridge: CPU load and frame pacing.
fn all_carts(roms: &Option<PathBuf>, args: ProfileArgs) -> AnyResult<()> {
    QUIET.store(true, Ordering::Relaxed);
    let list = super::smoke::carts(rom_dir(roms)?)?;
    let skip = if args.skip == 0 { 2400 } else { args.skip };
    let (press, tap) = if args.press.is_empty() && args.tap.is_empty() {
        super::smoke::default_input(skip + args.frames)
    } else {
        (args.press.clone(), args.tap.clone())
    };
    let jobs = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, list.len().max(1));
    let next = AtomicUsize::new(0);
    let rows: Mutex<Vec<Option<String>>> = Mutex::new(vec![None; list.len()]);
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((name, path)) = list.get(i) else {
                        break;
                    };
                    let row = cart_row(roms, path, &args.state, skip, args.frames, &press, &tap)
                        .unwrap_or_else(|e| format!("{:<54}", format!("error: {e}")));
                    rows.lock().unwrap()[i] = Some(format!("{row}  {name}"));
                }
            });
        }
    });
    let mut w: Box<dyn Write> = match &args.out {
        Some(p) => Box::new(BufWriter::new(fs::File::create(p)?)),
        None => Box::new(BufWriter::new(io::stdout().lock())),
    };
    writeln!(
        w,
        "# vblanks {}..{}; run% = CPU not halted (busy-waits count as running), \
         full = frames that never halted, pace = usual vblanks per page flip, \
         late = flips slower than pace",
        skip,
        skip + args.frames
    )?;
    writeln!(
        w,
        "{:>5} {:>5} {:>5} {:>6} {:>4} {:>4} {:<20}  cart",
        "run%", "irq%", "full", "flip/s", "pace", "late", "top routine"
    )?;
    for row in rows.into_inner()?.into_iter().flatten() {
        writeln!(w, "{row}")?;
    }
    w.flush()?;
    Ok(())
}

fn cart_row(
    roms: &Option<PathBuf>,
    path: &std::path::Path,
    state: &StateArgs,
    skip: u64,
    frames: u64,
    press: &[Press],
    tap: &[Tap],
) -> AnyResult<String> {
    let (mut sys, start) = start_system_with_carts(roms, [Some(path.to_owned()), None], state)?;
    let flips = profile_run(&mut sys, start, skip, frames, press, tap);
    let prof = sys.profiler().expect("profiling");
    let total = prof.total_cycles().max(1) as f64;
    let s = prof.frame_summary();
    let top = prof
        .routines()
        .into_iter()
        .filter(|(k, _)| !matches!(k, Key::Top | Key::Halt))
        .max_by_key(|(_, r)| r.self_cycles)
        .map(|(k, _)| Symbols::default().key(k))
        .unwrap_or_default();
    Ok(format!(
        "{:>5.1} {:>5.1} {:>5} {:>6.1} {:>4} {:>4} {:<20}",
        100.0 * (prof.total_cycles() - prof.idle_cycles()) as f64 / total,
        100.0 * prof.irq_cycles() as f64 / total,
        s.never_halted,
        flips.rate(s.frames),
        flips.pace().map_or("-".into(), |p| p.to_string()),
        flips.late(),
        top
    ))
}
