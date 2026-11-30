//! `profile`: where the emulated CPU spends its time.
//!
//! Every step's machine cycles (including DMA contention) are charged to the
//! routine running at the time. Routines are found with a shadow call stack:
//! a `call`/`cals` pushes a frame for its target, an interrupt pushes a frame
//! for its vector, and a frame is dropped once SP rises above the value it
//! had just after the push (a `ret`, `iret`, or code that pops its return
//! address). Code reaching the system-call gate gets a `sysNN` frame named by
//! r7. Halted cycles are idle time and are charged to `(halt)` under the
//! routine that halted.
//!
//! Code is keyed by where its bytes live (see `coverage`), so banked code is
//! told apart. Symbols come from `--symbols` files and from a `.sym` file
//! beside the cart (the homebrew studio writes one).

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use gc_core::System;
use gc_core::cpu::{Flow, Instr, disasm};
use gc_core::memory::Bank;

use super::coverage::{Loc, SYSCALL_GATE};
use crate::args::{AnyResult, Press, StateArgs, Tap, parse_press, parse_tap};
use crate::harness::{apply_input, finish_state, start_system_with_carts};

/// Deeper than any real program; past this the stack is assumed lost.
const MAX_DEPTH: usize = 512;
/// An SP rise this far above a frame's SP is a stack switch, not a return.
const DISCONTINUITY: u16 = 0x40;
const SPL: usize = 0x1D;
const SPH: usize = 0x1C;

#[derive(clap::Args)]
pub struct ProfileArgs {
    #[arg(long)]
    pub cart: Option<PathBuf>,
    #[arg(long)]
    pub cart2: Option<PathBuf>,
    /// Vblanks to run, counted from the start or loaded state.
    #[arg(long, default_value_t = 600)]
    pub frames: u64,
    /// Start counting after this many vblanks (skip boot and menus).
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
    #[command(flatten)]
    pub state: StateArgs,
}

/// What a call-tree node stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Key {
    /// Code running with no known caller.
    Top,
    Halt,
    Func(Loc),
    Syscall(u8),
    /// Vector address and handler location.
    Irq(u16, Loc),
}

struct Node {
    key: Key,
    parent: usize,
    self_cycles: u64,
    calls: u64,
}

struct Frame {
    node: usize,
    /// SP just after the frame's push; SP above this means it returned.
    sp: u16,
}

/// What one CPU step did, as the profiler needs it.
#[derive(Default)]
struct Step {
    cycles: u64,
    halted: bool,
    /// Interrupt taken: vector, handler location, SP after the entry push.
    irq: Option<(u16, Loc, u16)>,
    /// Location of the executed instruction.
    at: Option<Loc>,
    /// SP after the step.
    sp: u16,
    /// A call was executed to this location.
    call: Option<Loc>,
    /// r7, for naming system calls.
    r7: u8,
}

#[derive(Default)]
struct Hot {
    cycles: u64,
    count: u64,
    pc: u16,
    banks: Option<[Bank; 4]>,
    /// Node that most recently ran it, for naming its routine.
    node: usize,
}

struct Profiler {
    nodes: Vec<Node>,
    children: HashMap<(usize, Key), usize>,
    stack: Vec<Frame>,
    hot: HashMap<Loc, Hot>,
    idle: u64,
    total: u64,
    discontinuities: u64,
    /// When false, only the shadow stack is kept (`--skip`).
    counting: bool,
}

impl Profiler {
    fn new() -> Self {
        Profiler {
            nodes: vec![Node { key: Key::Top, parent: 0, self_cycles: 0, calls: 0 }],
            children: HashMap::new(),
            stack: Vec::new(),
            hot: HashMap::new(),
            idle: 0,
            total: 0,
            discontinuities: 0,
            counting: true,
        }
    }

    fn current(&self) -> usize {
        self.stack.last().map_or(0, |f| f.node)
    }

    fn child(&mut self, parent: usize, key: Key) -> usize {
        let next = self.nodes.len();
        let id = *self.children.entry((parent, key)).or_insert(next);
        if id == next {
            self.nodes.push(Node { key, parent, self_cycles: 0, calls: 0 });
        }
        id
    }

    fn push(&mut self, key: Key, sp: u16) {
        if self.stack.len() >= MAX_DEPTH {
            self.stack.clear();
            self.discontinuities += 1;
        }
        let node = self.child(self.current(), key);
        if self.counting {
            self.nodes[node].calls += 1;
        }
        self.stack.push(Frame { node, sp });
    }

    fn unwind(&mut self, sp: u16) {
        while let Some(f) = self.stack.last() {
            if f.sp >= sp {
                break;
            }
            if sp - f.sp > DISCONTINUITY {
                self.discontinuities += 1;
            }
            self.stack.pop();
        }
    }

    fn record(&mut self, s: &Step) {
        if let Some((vector, handler, sp)) = s.irq {
            self.push(Key::Irq(vector, handler), sp);
        }
        let Some(at) = s.at.filter(|_| !s.halted) else {
            if self.counting {
                let node = self.child(self.current(), Key::Halt);
                self.nodes[node].self_cycles += s.cycles;
                self.idle += s.cycles;
                self.total += s.cycles;
            }
            return;
        };
        if self.counting {
            // A `ret` is charged to the routine it leaves.
            let node = self.current();
            self.nodes[node].self_cycles += s.cycles;
            self.total += s.cycles;
            let hot = self.hot.entry(at).or_default();
            hot.cycles += s.cycles;
            hot.count += 1;
            hot.node = node;
        }
        self.unwind(s.sp);
        if at == Loc::Kernel(SYSCALL_GATE) {
            // A stub (`pushw rr6; mov r7,#n`) jumps here and the dispatcher
            // pops rr6, so the call ends when its stub's caller is returned to.
            self.push(Key::Syscall(s.r7), s.sp.wrapping_add(2));
        } else if let Some(target) = s.call {
            self.push(Key::Func(target), s.sp);
        }
    }

    /// Per key: (self, inclusive) cycles and calls. Also cycles under interrupts.
    fn totals(&self) -> (BTreeMap<Key, (u64, u64, u64)>, u64) {
        let mut out: BTreeMap<Key, (u64, u64, u64)> = BTreeMap::new();
        let mut in_irq = 0;
        let mut path = Vec::new();
        for (id, node) in self.nodes.iter().enumerate() {
            let e = out.entry(node.key).or_default();
            e.0 += node.self_cycles;
            e.2 += node.calls;
            if node.self_cycles == 0 {
                continue;
            }
            self.path(id, &mut path);
            if path.iter().any(|&n| matches!(self.nodes[n].key, Key::Irq(..))) {
                in_irq += node.self_cycles;
            }
            let mut seen: Vec<Key> = Vec::with_capacity(path.len());
            for &n in &path {
                let k = self.nodes[n].key;
                if !seen.contains(&k) {
                    seen.push(k);
                    out.entry(k).or_default().1 += node.self_cycles;
                }
            }
        }
        (out, in_irq)
    }

    /// Node ids from the outermost frame to `id` (the root only for itself).
    fn path(&self, mut id: usize, out: &mut Vec<usize>) {
        out.clear();
        while id != 0 {
            out.push(id);
            id = self.nodes[id].parent;
        }
        if out.is_empty() {
            out.push(0);
        }
        out.reverse();
    }
}

/// Symbol names by location.
#[derive(Default)]
struct Symbols(BTreeMap<Loc, String>);

impl Symbols {
    fn load(&mut self, path: &Path) -> AnyResult<()> {
        let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        for (i, line) in text.lines().enumerate() {
            let line = line.split([';', '#']).next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (loc, name) = line
                .split_once(char::is_whitespace)
                .ok_or_else(|| format!("{}:{}: expected `location name`", path.display(), i + 1))?;
            match parse_loc(loc) {
                Some(Some(loc)) => {
                    self.0.insert(loc, name.trim().to_owned());
                }
                // A banked CPU address with no bank: nothing to attach it to.
                Some(None) => {}
                None => {
                    return Err(format!("{}:{}: bad location '{loc}'", path.display(), i + 1).into());
                }
            }
        }
        Ok(())
    }

    /// `name`, `name+off` for the nearest symbol before it in the same
    /// region, or the raw location.
    fn name(&self, loc: Loc) -> String {
        if let Some((&at, name)) = self.0.range(..=loc).next_back()
            && same_region(at, loc)
        {
            let off = offset(loc) - offset(at);
            return if off == 0 { name.clone() } else { format!("{name}+{off:X}") };
        }
        loc.label()
    }

    fn key(&self, key: Key) -> String {
        match key {
            Key::Top => "(top)".into(),
            Key::Halt => "(halt)".into(),
            Key::Func(loc) => self.name(loc),
            Key::Syscall(n) => match syscall_name(n) {
                Some(name) => format!("sys{n:02X}:{name}"),
                None => format!("sys{n:02X}"),
            },
            Key::Irq(v, loc) => format!("irq:{v:04X}:{}", self.name(loc)),
        }
    }
}

/// Short names for the confirmed system calls (docs/bios-map.md section 5.1).
fn syscall_name(n: u8) -> Option<&'static str> {
    Some(match n {
        0x00 => "gfx_init",
        0x10 => "set_cursor",
        0x11 => "set_text_window",
        0x18 => "set_font",
        0x19 => "set_text_attr",
        0x1B => "fill_rows",
        0x1D => "draw_image",
        0x20 => "blit_page0",
        0x22 => "blit_page1",
        0x21 | 0x24 | 0x25 => "fill_rect",
        0x23 | 0x2E => "blit_palette",
        0x28 | 0x29 => "blit_mode",
        0x2C => "set_transparency",
        0x2D => "set_ink",
        0x2F => "get_event",
        0x30 => "set_event_mask",
        0x31 => "timer_start",
        0x32 => "timer_stop",
        0x33 => "play_sample",
        0x34 => "sound_control",
        0x35 => "get_time",
        0x36 => "get_date",
        0x3C => "uart_init",
        0x3D => "uart_open",
        0x3F => "uart_send",
        0x40 => "uart_receive",
        0x43 | 0x46 => "far_read",
        0x44 => "far_call",
        0x45 => "map_bank",
        0x47 => "far_copy",
        0x4C => "high_score",
        0x4E => "click",
        0x4F => "test_busy",
        0x50 => "timer_expired",
        0x51 => "delay",
        0x52 => "reset_power_off",
        0x53 => "reset_palette",
        0x54 => "show_page1",
        0x55 => "show_page0",
        0x56 => "dma_copy_ext",
        0x57 => "flip_page",
        0x5C => "raw_dma",
        0x60 | 0x61 => "raw_blit",
        0x6B => "draw_bios_background",
        0x6E => "exit_to_bios",
        0x6F => "set_irq_handler",
        0x7A => "scan_keys",
        0x7B => "read_buttons",
        _ => return None,
    })
}

fn offset(loc: Loc) -> u32 {
    match loc {
        Loc::Ram(a) | Loc::Internal(a) => u32::from(a),
        Loc::Kernel(o) | Loc::Cart(_, o) => o,
    }
}

fn same_region(a: Loc, b: Loc) -> bool {
    match (a, b) {
        (Loc::Cart(x, _), Loc::Cart(y, _)) => x == y,
        _ => std::mem::discriminant(&a) == std::mem::discriminant(&b),
    }
}

/// Parses a symbol location. `Some(None)` is a valid but banked CPU address.
fn parse_loc(s: &str) -> Option<Option<Loc>> {
    let (region, value) = s.split_once(':')?;
    let hex = |v: &str| u32::from_str_radix(v.trim_start_matches('$'), 16).ok();
    let v = hex(value)?;
    let addr = || u16::try_from(v).ok();
    Some(Some(match region {
        "--" => {
            let a = addr()?;
            match a {
                0x1000..=0x1FFF => Loc::Internal(a),
                0x2000..=0x9FFF => return Some(None),
                _ => Loc::Ram(a),
            }
        }
        "ram" => Loc::Ram(addr()?),
        "int" => Loc::Internal(addr()?),
        "k" => Loc::Kernel(v),
        "cart1" => Loc::Cart(0, v),
        "cart2" => Loc::Cart(1, v),
        bank => {
            let b = u32::from(u8::from_str_radix(bank, 16).ok()?);
            Loc::Cart(0, (b << 13) | (v & 0x1FFF))
        }
    }))
}

/// Current SP, read from the registers (the CPU's copy can be stale between steps).
fn read_sp(sys: &System) -> u16 {
    let ram = &sys.bus().ram;
    let lo = u16::from(ram[SPL]);
    if sys.cpu().sp16() { lo | (u16::from(ram[SPH]) << 8) } else { lo }
}

/// Decodes the instruction at `at` as it was mapped under `banks`.
fn decode_under(sys: &mut System, at: u16, banks: [Bank; 4]) -> Instr {
    if sys.bus().banks == banks {
        return sys.cpu().decode_at(sys.bus(), at);
    }
    let saved = std::mem::replace(&mut sys.bus_mut().banks, banks);
    let instr = sys.cpu().decode_at(sys.bus(), at);
    sys.bus_mut().banks = saved;
    instr
}

pub fn run(roms: &Option<PathBuf>, args: ProfileArgs) -> AnyResult<()> {
    let ProfileArgs { cart, cart2, frames, skip, press, tap, symbols, top, folded, out, state } =
        args;
    let mut syms = Symbols::default();
    if let Some(sym) = cart.as_ref().map(|c| c.with_extension("sym"))
        && sym.is_file()
    {
        syms.load(&sym)?;
    }
    for path in &symbols {
        syms.load(path)?;
    }
    let (mut sys, start) = start_system_with_carts(roms, [cart, cart2], &state)?;
    let mut prof = Profiler::new();
    // Per counted frame: (total, idle) cycles.
    let mut per_frame: Vec<(u64, u64)> = Vec::new();
    let mut frame_at = (sys.frame(), 0u64, 0u64);
    while sys.frame() - start < skip + frames {
        apply_input(&mut sys, start, &press, &tap);
        let counting = sys.frame() - start >= skip;
        let banks = sys.bus().banks;
        let sp_before = read_sp(&sys);
        let cycles_before = sys.cycles();
        let info = sys.step();
        let mut step = Step {
            cycles: sys.cycles() - cycles_before,
            halted: info.halted,
            sp: sys.cpu().sp,
            r7: sys.cpu().r(7),
            ..Step::default()
        };
        if !info.halted {
            let at = sys.cpu().last_pc;
            let loc = Loc::of(&banks, at);
            step.at = Some(loc);
            if let Some(v) = info.took_interrupt {
                // Entry pushes PC and PS1, then the handler's first instruction runs.
                step.irq = Some((v, loc, sp_before.wrapping_sub(3)));
            }
            let instr = decode_under(&mut sys, at, banks);
            if matches!(instr.flow(), Flow::Call(_) | Flow::CallIndirect) {
                step.call = Some(Loc::of(&sys.bus().banks, sys.cpu().pc));
            }
            if counting {
                let hot = prof.hot.entry(loc).or_default();
                if hot.banks.is_none() {
                    hot.pc = at;
                    hot.banks = Some(banks);
                }
            }
        } else if let Some(v) = info.took_interrupt {
            let handler = Loc::of(&sys.bus().banks, sys.cpu().pc);
            step.irq = Some((v, handler, sp_before.wrapping_sub(3)));
        }
        // While skipping, only the shadow stack is kept in step.
        prof.counting = counting;
        prof.record(&step);
        if counting {
            frame_at.1 += step.cycles;
            if step.halted {
                frame_at.2 += step.cycles;
            }
        }
        if sys.frame() != frame_at.0 {
            if counting && frame_at.1 > 0 {
                per_frame.push((frame_at.1, frame_at.2));
            }
            frame_at = (sys.frame(), 0, 0);
        }
    }

    let mut w: Box<dyn Write> = match &out {
        Some(p) => Box::new(BufWriter::new(fs::File::create(p)?)),
        None => Box::new(BufWriter::new(io::stdout().lock())),
    };
    report(&mut w, &mut sys, &prof, &syms, &per_frame, top)?;
    w.flush()?;
    drop(w);
    if let Some(path) = folded {
        let mut f = BufWriter::new(fs::File::create(&path)?);
        write_folded(&mut f, &prof, &syms)?;
        f.flush()?;
    }
    finish_state(&sys, &state)?;
    Ok(())
}

fn report(
    w: &mut dyn Write,
    sys: &mut System,
    prof: &Profiler,
    syms: &Symbols,
    per_frame: &[(u64, u64)],
    top: usize,
) -> io::Result<()> {
    let total = prof.total.max(1);
    let pct = |n: u64| 100.0 * n as f64 / total as f64;
    let (keys, in_irq) = prof.totals();
    writeln!(
        w,
        "# {} frames, {} cycles: running {:.1}%, halted {:.1}%, in interrupts {:.1}%",
        per_frame.len(),
        prof.total,
        pct(prof.total - prof.idle),
        pct(prof.idle),
        pct(in_irq)
    )?;
    if !per_frame.is_empty() {
        let load: Vec<f64> = per_frame
            .iter()
            .map(|&(t, i)| 100.0 * (t - i) as f64 / t.max(1) as f64)
            .collect();
        let avg = load.iter().sum::<f64>() / load.len() as f64;
        let min = load.iter().copied().fold(f64::INFINITY, f64::min);
        let max = load.iter().copied().fold(0.0, f64::max);
        let full = per_frame.iter().filter(|&&(_, i)| i == 0).count();
        writeln!(
            w,
            "# running per frame: avg {avg:.1}% min {min:.1}% max {max:.1}%; {full} frames never halted\n\
             # (a busy-wait loop counts as running: look for it in [hot])"
        )?;
    }
    if prof.discontinuities > 0 {
        writeln!(w, "# stack switches seen: {} (callers above them are lost)", prof.discontinuities)?;
    }

    let mut rows: Vec<(&Key, &(u64, u64, u64))> =
        keys.iter().filter(|(_, v)| v.0 > 0 || v.1 > 0).collect();
    rows.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(b.1.1.cmp(&a.1.1)));
    writeln!(w, "\n[self]  self%  incl%     calls  routine")?;
    for (k, (s, i, c)) in rows.iter().take(top) {
        writeln!(w, "{:>13.1} {:>6.1} {:>9}  {}", pct(*s), pct(*i), c, syms.key(**k))?;
    }
    rows.retain(|(k, _)| !matches!(k, Key::Top | Key::Halt));
    rows.sort_by(|a, b| b.1.1.cmp(&a.1.1).then(b.1.0.cmp(&a.1.0)));
    writeln!(w, "\n[inclusive]  incl%  self%     calls  routine")?;
    for (k, (s, i, c)) in rows.iter().take(top) {
        writeln!(w, "{:>18.1} {:>6.1} {:>9}  {}", pct(*i), pct(*s), c, syms.key(**k))?;
    }

    let mut hot: Vec<(&Loc, &Hot)> = prof.hot.iter().filter(|(_, h)| h.count > 0).collect();
    hot.sort_by_key(|h| std::cmp::Reverse(h.1.cycles));
    writeln!(w, "\n[hot]  cycles%     count  location             instruction           in")?;
    for (loc, h) in hot.iter().take(top) {
        let text = match h.banks {
            Some(banks) => disasm(&decode_under(sys, h.pc, banks)),
            None => String::new(),
        };
        writeln!(
            w,
            "{:>13.1} {:>9}  {:<19} {:<21} {}",
            pct(h.cycles),
            h.count,
            format!("{} {:04X}", loc.label(), h.pc),
            text,
            // A symbol near the instruction, else the routine that ran it.
            match syms.name(**loc) {
                raw if raw == loc.label() => syms.key(prof.nodes[h.node].key),
                named => named,
            },
        )?;
    }
    Ok(())
}

fn write_folded(w: &mut dyn Write, prof: &Profiler, syms: &Symbols) -> io::Result<()> {
    let mut path = Vec::new();
    let mut lines: BTreeMap<String, u64> = BTreeMap::new();
    for (id, node) in prof.nodes.iter().enumerate() {
        if node.self_cycles == 0 {
            continue;
        }
        prof.path(id, &mut path);
        let names: Vec<String> = path
            .iter()
            .map(|&n| syms.key(prof.nodes[n].key).replace([';', ' '], "_"))
            .collect();
        *lines.entry(names.join(";")).or_default() += node.self_cycles;
    }
    for (stack, cycles) in lines {
        writeln!(w, "{stack} {cycles}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exec(p: &mut Profiler, at: Loc, sp: u16, cycles: u64) {
        p.record(&Step { cycles, at: Some(at), sp, ..Step::default() });
    }

    fn call(p: &mut Profiler, at: Loc, target: Loc, sp: u16) {
        p.record(&Step { cycles: 10, at: Some(at), sp, call: Some(target), ..Step::default() });
    }

    const MAIN: Loc = Loc::Cart(0, 0x40100);
    const F: Loc = Loc::Cart(0, 0x40200);
    const G: Loc = Loc::Cart(0, 0x40300);

    #[test]
    fn calls_nest_and_unwind_on_sp() {
        let mut p = Profiler::new();
        exec(&mut p, MAIN, 0x100, 5);
        call(&mut p, MAIN, F, 0xFE);
        exec(&mut p, F, 0xFC, 20); // push inside f
        call(&mut p, F, G, 0xFA);
        exec(&mut p, G, 0xFA, 7);
        exec(&mut p, G, 0xFC, 3); // ret from g
        exec(&mut p, F, 0xFE, 1); // pop
        exec(&mut p, F, 0x100, 2); // ret from f
        exec(&mut p, MAIN, 0x100, 4);
        let (t, _) = p.totals();
        assert_eq!(t[&Key::Func(G)].0, 7 + 3);
        assert_eq!(t[&Key::Func(F)], (20 + 10 + 1 + 2, 20 + 10 + 1 + 2 + 10, 1));
        assert_eq!(t[&Key::Top].0, 5 + 10 + 4);
        assert!(p.stack.is_empty());
    }

    #[test]
    fn interrupts_nest_under_the_interrupted_routine_and_end_on_iret() {
        let mut p = Profiler::new();
        call(&mut p, MAIN, F, 0xFE);
        let h = Loc::Kernel(0x1234);
        p.record(&Step {
            cycles: 30,
            irq: Some((0xFFF0, h, 0xFB)),
            at: Some(h),
            sp: 0xFA,
            ..Step::default()
        });
        exec(&mut p, h, 0xFE, 8); // iret
        exec(&mut p, F, 0xFE, 2);
        let (t, in_irq) = p.totals();
        assert_eq!(t[&Key::Irq(0xFFF0, h)].0, 38);
        assert_eq!(in_irq, 38);
        assert_eq!(p.stack.len(), 1);
        assert_eq!(t[&Key::Func(F)], (2, 40, 1));
    }

    #[test]
    fn syscall_gate_is_named_by_r7_and_survives_the_dispatcher_pop() {
        let mut p = Profiler::new();
        let gate = Loc::Kernel(SYSCALL_GATE);
        call(&mut p, MAIN, F, 0xFE); // call the stub
        exec(&mut p, F, 0xFC, 2); // pushw rr6
        p.record(&Step { cycles: 6, at: Some(gate), sp: 0xFC, r7: 0x1A, ..Step::default() });
        exec(&mut p, Loc::Kernel(0x5D9E), 0xFE, 5); // dispatcher popw rr6
        exec(&mut p, Loc::Kernel(0x5000), 0xFE, 40);
        exec(&mut p, Loc::Kernel(0x5002), 0x100, 9); // ret to the stub's caller
        let (t, _) = p.totals();
        assert_eq!(t[&Key::Syscall(0x1A)], (54, 54, 1));
        assert_eq!(t[&Key::Func(F)], (8, 62, 1));
        assert!(p.stack.is_empty());
    }

    #[test]
    fn halts_are_idle_under_the_current_routine() {
        let mut p = Profiler::new();
        call(&mut p, MAIN, F, 0xFE);
        p.record(&Step { cycles: 100, halted: true, sp: 0xFE, ..Step::default() });
        assert_eq!(p.idle, 100);
        let halt = p.children[&(p.current(), Key::Halt)];
        assert_eq!(p.nodes[halt].self_cycles, 100);
    }

    #[test]
    fn symbol_locations_parse_and_name_offsets() {
        assert_eq!(parse_loc("20:4010"), Some(Some(Loc::Cart(0, 0x40010))));
        assert_eq!(parse_loc("21:6002"), Some(Some(Loc::Cart(0, 0x42002))));
        assert_eq!(parse_loc("--:0300"), Some(Some(Loc::Ram(0x300))));
        assert_eq!(parse_loc("--:4000"), Some(None));
        assert_eq!(parse_loc("k:040F1"), Some(Some(Loc::Kernel(0x40F1))));
        assert_eq!(parse_loc("nope"), None);
        let mut s = Symbols::default();
        s.0.insert(Loc::Cart(0, 0x40010), "main".into());
        assert_eq!(s.name(Loc::Cart(0, 0x40010)), "main");
        assert_eq!(s.name(Loc::Cart(0, 0x40014)), "main+4");
        assert_eq!(s.name(Loc::Kernel(0x40014)), "k:40014");
    }
}
