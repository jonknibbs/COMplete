//! Host-only CPU profiler: where the emulated CPU spends its cycles.
//!
//! Enabled with [`crate::System::set_profiling`]. Every step's machine cycles
//! (DMA contention included) are charged to the routine running at the time.
//! Routines are found with a shadow call stack: a `call`/`cals` pushes a frame
//! for its target, an interrupt pushes a frame for its vector, and a frame is
//! dropped once SP rises above the value it had just after the push (a `ret`,
//! `iret`, or code that pops its return address). Code reaching the
//! system-call gate gets a `sysNN` frame named by r7. Halted cycles are idle
//! time, charged to `(halt)` under the routine that halted.
//!
//! Code is keyed by where its bytes live ([`Loc`]), so banked code is told
//! apart. [`Symbols`] names locations from `gcs asm` `.sym` files.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;

use crate::bus::{Bank, BankSource};

/// Kernel offset of the system-call gate (`jmp $3D90` at CPU $20F1); the
/// call number is in r7.
pub const SYSCALL_GATE: u32 = 0x040F1;
/// Deeper than any real program; past this the stack is assumed lost.
const MAX_DEPTH: usize = 512;
/// An SP rise this far above a frame's SP is a stack switch, not a return.
const DISCONTINUITY: u16 = 0x40;
/// Recent frames kept for [`Profiler::frames`].
const FRAME_HISTORY: usize = 600;

/// Where an instruction's bytes come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Loc {
    Ram(u16),
    Internal(u16),
    /// Offset into the external BIOS (kernel) ROM.
    Kernel(u32),
    /// Cartridge slot and ROM offset.
    Cart(usize, u32),
}

impl Loc {
    /// Where CPU address `pc` points under `banks`.
    pub fn of(banks: &[Bank; 4], pc: u16) -> Loc {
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

    /// `ram:0300`, `int:1076`, `k:040F1` or `cart1:040020`.
    pub fn label(self) -> String {
        match self {
            Loc::Ram(a) => format!("ram:{a:04X}"),
            Loc::Internal(a) => format!("int:{a:04X}"),
            Loc::Kernel(o) => format!("k:{o:05X}"),
            Loc::Cart(s, o) => format!("cart{}:{o:06X}", s + 1),
        }
    }

    pub fn is_kernel(self) -> bool {
        matches!(self, Loc::Kernel(_))
    }

    /// Code that belongs to the BIOS: kernel or internal ROM.
    pub fn is_bios(self) -> bool {
        matches!(self, Loc::Kernel(_) | Loc::Internal(_))
    }

    fn offset(self) -> u32 {
        match self {
            Loc::Ram(a) | Loc::Internal(a) => u32::from(a),
            Loc::Kernel(o) | Loc::Cart(_, o) => o,
        }
    }

    fn same_region(self, other: Loc) -> bool {
        match (self, other) {
            (Loc::Cart(x, _), Loc::Cart(y, _)) => x == y,
            _ => std::mem::discriminant(&self) == std::mem::discriminant(&other),
        }
    }
}

/// What a call-tree node stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    /// Code running with no known caller.
    Top,
    Halt,
    Func(Loc),
    Syscall(u8),
    /// Vector address and handler location.
    Irq(u16, Loc),
}

/// Cycles charged to one routine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RoutineStats {
    /// Cycles spent in the routine's own code.
    pub self_cycles: u64,
    /// Cycles spent in it and everything it called.
    pub incl_cycles: u64,
    pub calls: u64,
}

/// Sorts routines by own cycles, most first, then inclusive cycles. Ties
/// break on the routine, so a profile always lists the same order.
pub fn rank_by_self(rows: &mut [(Key, RoutineStats)]) {
    rows.sort_by(|a, b| {
        (b.1.self_cycles, b.1.incl_cycles, a.0).cmp(&(a.1.self_cycles, a.1.incl_cycles, b.0))
    });
}

/// Sorts routines by inclusive cycles, most first, then own cycles; ties
/// break on the routine.
pub fn rank_by_inclusive(rows: &mut [(Key, RoutineStats)]) {
    rows.sort_by(|a, b| {
        (b.1.incl_cycles, b.1.self_cycles, a.0).cmp(&(a.1.incl_cycles, a.1.self_cycles, b.0))
    });
}

/// Sorts instructions by cycles, most first; ties break on the location.
pub fn rank_hot(rows: &mut [(Loc, HotSpot)]) {
    rows.sort_by_key(|&(loc, h)| (std::cmp::Reverse(h.cycles), loc));
}

/// Machine cycles of one emulated frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameLoad {
    pub total: u64,
    /// Halted cycles.
    pub idle: u64,
    /// Cycles inside interrupt handlers.
    pub irq: u64,
}

impl FrameLoad {
    /// Share of the frame the CPU was running, 0-1.
    pub fn running(&self) -> f64 {
        (self.total - self.idle) as f64 / self.total.max(1) as f64
    }
}

/// Running share over every counted frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameSummary {
    pub frames: u64,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub never_halted: u64,
}

/// An instruction's cost.
#[derive(Debug, Clone, Copy)]
pub struct HotSpot {
    pub cycles: u64,
    pub count: u64,
    /// CPU address and the banks it was first seen under, for disassembly.
    pub pc: u16,
    pub banks: [Bank; 4],
    /// Routine that last ran it.
    pub routine: Key,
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
#[derive(Clone, Copy)]
pub(crate) struct Step {
    pub cycles: u64,
    pub halted: bool,
    /// Interrupt taken: vector, handler location, SP after the entry push.
    pub irq: Option<(u16, Loc, u16)>,
    /// Location, CPU address and banks of the executed instruction.
    pub at: Option<(Loc, u16, [Bank; 4])>,
    /// SP after the step.
    pub sp: u16,
    /// A call was executed to this location.
    pub call: Option<Loc>,
    /// r7, for naming system calls.
    pub r7: u8,
}

pub struct Profiler {
    nodes: Vec<Node>,
    children: HashMap<(usize, Key), usize>,
    stack: Vec<Frame>,
    /// Interrupt frames on the stack.
    irq_frames: usize,
    hot: HashMap<Loc, HotSpot>,
    counting: bool,
    total: u64,
    idle: u64,
    in_irq: u64,
    discontinuities: u64,
    frame: FrameLoad,
    frames: VecDeque<FrameLoad>,
    summary: FrameSummary,
}

impl Default for Profiler {
    fn default() -> Self {
        Self::new()
    }
}

impl Profiler {
    pub fn new() -> Self {
        Profiler {
            nodes: vec![Node { key: Key::Top, parent: 0, self_cycles: 0, calls: 0 }],
            children: HashMap::new(),
            stack: Vec::new(),
            irq_frames: 0,
            hot: HashMap::new(),
            counting: true,
            total: 0,
            idle: 0,
            in_irq: 0,
            discontinuities: 0,
            frame: FrameLoad::default(),
            frames: VecDeque::new(),
            summary: FrameSummary { min: f64::INFINITY, ..FrameSummary::default() },
        }
    }

    /// While off, only the shadow stack is kept (to skip a boot, say).
    pub fn set_counting(&mut self, counting: bool) {
        self.counting = counting;
    }

    /// Forgets every count but keeps tracking the call stack.
    pub fn clear(&mut self) {
        for node in &mut self.nodes {
            node.self_cycles = 0;
            node.calls = 0;
        }
        self.hot.clear();
        self.total = 0;
        self.idle = 0;
        self.in_irq = 0;
        self.discontinuities = 0;
        self.frame = FrameLoad::default();
        self.frames.clear();
        self.summary = FrameSummary { min: f64::INFINITY, ..FrameSummary::default() };
    }

    /// The machine was reset or restored: the call stack is unknown.
    pub fn reset_stack(&mut self) {
        self.stack.clear();
        self.irq_frames = 0;
    }

    pub fn total_cycles(&self) -> u64 {
        self.total
    }

    pub fn idle_cycles(&self) -> u64 {
        self.idle
    }

    pub fn irq_cycles(&self) -> u64 {
        self.in_irq
    }

    /// Stack switches seen; callers above them are lost.
    pub fn discontinuities(&self) -> u64 {
        self.discontinuities
    }

    /// Recent completed frames, oldest first.
    pub fn frames(&self) -> &VecDeque<FrameLoad> {
        &self.frames
    }

    pub fn frame_summary(&self) -> FrameSummary {
        let mut s = self.summary;
        if s.frames == 0 {
            s.min = 0.0;
        } else {
            s.avg /= s.frames as f64;
        }
        s
    }

    pub fn hot_spots(&self) -> impl Iterator<Item = (Loc, &HotSpot)> {
        self.hot.iter().map(|(&loc, h)| (loc, h))
    }

    /// Cycles and calls per routine. Recursion counts once in inclusive time.
    pub fn routines(&self) -> HashMap<Key, RoutineStats> {
        let mut out: HashMap<Key, RoutineStats> = HashMap::new();
        let mut path = Vec::new();
        let mut seen: Vec<Key> = Vec::new();
        for (id, node) in self.nodes.iter().enumerate() {
            let e = out.entry(node.key).or_default();
            e.self_cycles += node.self_cycles;
            e.calls += node.calls;
            if node.self_cycles == 0 {
                continue;
            }
            self.path(id, &mut path);
            seen.clear();
            for &n in &path {
                let k = self.nodes[n].key;
                if !seen.contains(&k) {
                    seen.push(k);
                    out.entry(k).or_default().incl_cycles += node.self_cycles;
                }
            }
        }
        out.retain(|_, s| s.self_cycles > 0 || s.incl_cycles > 0 || s.calls > 0);
        out
    }

    /// Folded stacks (`a;b;c`, self cycles) for speedscope or inferno.
    pub fn folded(&self, symbols: &Symbols) -> BTreeMap<String, u64> {
        let mut path = Vec::new();
        let mut lines: BTreeMap<String, u64> = BTreeMap::new();
        for (id, node) in self.nodes.iter().enumerate() {
            if node.self_cycles == 0 {
                continue;
            }
            self.path(id, &mut path);
            let names: Vec<String> = path
                .iter()
                .map(|&n| symbols.key(self.nodes[n].key).replace([';', ' '], "_"))
                .collect();
            *lines.entry(names.join(";")).or_default() += node.self_cycles;
        }
        lines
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
            self.reset_stack();
            self.discontinuities += 1;
        }
        let node = self.child(self.current(), key);
        if self.counting {
            self.nodes[node].calls += 1;
        }
        if matches!(key, Key::Irq(..)) {
            self.irq_frames += 1;
        }
        self.stack.push(Frame { node, sp });
    }

    fn unwind(&mut self, sp: u16) {
        while let Some(f) = self.stack.last() {
            if f.sp >= sp {
                break;
            }
            if sp - f.sp > DISCONTINUITY && self.counting {
                self.discontinuities += 1;
            }
            if matches!(self.nodes[f.node].key, Key::Irq(..)) {
                self.irq_frames -= 1;
            }
            self.stack.pop();
        }
    }

    fn charge(&mut self, node: usize, cycles: u64) {
        self.nodes[node].self_cycles += cycles;
        self.total += cycles;
        self.frame.total += cycles;
        if self.irq_frames > 0 {
            self.in_irq += cycles;
            self.frame.irq += cycles;
        }
    }

    pub(crate) fn record(&mut self, s: &Step) {
        if let Some((vector, handler, sp)) = s.irq {
            self.push(Key::Irq(vector, handler), sp);
        }
        let Some((at, pc, banks)) = s.at.filter(|_| !s.halted) else {
            if self.counting {
                let node = self.child(self.current(), Key::Halt);
                self.charge(node, s.cycles);
                self.idle += s.cycles;
                self.frame.idle += s.cycles;
            }
            return;
        };
        if self.counting {
            // A `ret` is charged to the routine it leaves.
            let node = self.current();
            self.charge(node, s.cycles);
            let routine = self.nodes[node].key;
            let hot = self.hot.entry(at).or_insert(HotSpot {
                cycles: 0,
                count: 0,
                pc,
                banks,
                routine,
            });
            hot.cycles += s.cycles;
            hot.count += 1;
            hot.routine = routine;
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

    /// Closes the current frame's counts.
    pub(crate) fn end_frame(&mut self) {
        let frame = std::mem::take(&mut self.frame);
        if !self.counting || frame.total == 0 {
            return;
        }
        let running = frame.running();
        let s = &mut self.summary;
        s.frames += 1;
        s.avg += running;
        s.min = s.min.min(running);
        s.max = s.max.max(running);
        if frame.idle == 0 {
            s.never_halted += 1;
        }
        if self.frames.len() == FRAME_HISTORY {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }
}

/// The largest symbol file read: far more than `gcs asm` writes for the
/// largest cart.
pub const MAX_SYMBOL_FILE: u64 = 16 << 20;

/// Symbol names by location.
#[derive(Default, Clone)]
pub struct Symbols(BTreeMap<Loc, String>);

impl Symbols {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds the symbols in `path`. A `.sym` beside a cart is loaded without
    /// asking, so the file is size-checked before it is read.
    pub fn load_file(&mut self, path: &Path) -> Result<(), String> {
        let text = crate::file::read_text_capped(path, MAX_SYMBOL_FILE)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        self.parse(&text).map_err(|e| format!("{}:{e}", path.display()))
    }

    /// One symbol per line: `BB:AAAA name` (cart bank, as `gcs asm` writes;
    /// slot 1), `--:AAAA name` (RAM or internal ROM), or a [`Loc::label`]
    /// (`k:05ABC name`, `cart2:040123 name`). `;` and `#` start comments.
    pub fn parse(&mut self, text: &str) -> Result<(), String> {
        for (i, line) in text.lines().enumerate() {
            let line = line.split([';', '#']).next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (loc, name) = line
                .split_once(char::is_whitespace)
                .ok_or_else(|| format!("{}: expected `location name`", i + 1))?;
            match parse_loc(loc) {
                Some(Some(loc)) => {
                    self.0.insert(loc, name.trim().to_owned());
                }
                // A banked CPU address with no bank: nothing to attach it to.
                Some(None) => {}
                None => return Err(format!("{}: bad location '{loc}'", i + 1)),
            }
        }
        Ok(())
    }

    /// `name`, `name+off` for the nearest symbol before it in the same
    /// region, or the raw location.
    pub fn name(&self, loc: Loc) -> String {
        self.named(loc).unwrap_or_else(|| loc.label())
    }

    /// Like [`Self::name`], but `None` when no symbol covers `loc`.
    pub fn named(&self, loc: Loc) -> Option<String> {
        let (&at, name) = self.0.range(..=loc).next_back()?;
        if !at.same_region(loc) {
            return None;
        }
        let off = loc.offset() - at.offset();
        Some(if off == 0 { name.clone() } else { format!("{name}+{off:X}") })
    }

    pub fn key(&self, key: Key) -> String {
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

/// Parses a symbol location. `Some(None)` is a valid but banked CPU address.
fn parse_loc(s: &str) -> Option<Option<Loc>> {
    let (region, value) = s.split_once(':')?;
    let v = u32::from_str_radix(value.trim_start_matches('$'), 16).ok()?;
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

/// Short names for the confirmed system calls (docs/bios-map.md section 5.1).
pub fn syscall_name(n: u8) -> Option<&'static str> {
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

#[cfg(test)]
mod tests {
    use super::*;

    const NO_BANKS: [Bank; 4] = [Bank { source: BankSource::Kernel, offset: 0 }; 4];
    const MAIN: Loc = Loc::Cart(0, 0x40100);
    const F: Loc = Loc::Cart(0, 0x40200);
    const G: Loc = Loc::Cart(0, 0x40300);

    fn step(at: Loc, sp: u16, cycles: u64) -> Step {
        Step {
            cycles,
            halted: false,
            irq: None,
            at: Some((at, 0, NO_BANKS)),
            sp,
            call: None,
            r7: 0,
        }
    }

    fn exec(p: &mut Profiler, at: Loc, sp: u16, cycles: u64) {
        p.record(&step(at, sp, cycles));
    }

    fn call(p: &mut Profiler, at: Loc, target: Loc, sp: u16) {
        p.record(&Step { call: Some(target), ..step(at, sp, 10) });
    }

    fn stats(self_cycles: u64, incl_cycles: u64, calls: u64) -> RoutineStats {
        RoutineStats { self_cycles, incl_cycles, calls }
    }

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
        let t = p.routines();
        assert_eq!(t[&Key::Func(G)], stats(7 + 3, 7 + 3, 1));
        assert_eq!(t[&Key::Func(F)], stats(20 + 10 + 1 + 2, 20 + 10 + 1 + 2 + 10, 1));
        assert_eq!(t[&Key::Top].self_cycles, 5 + 10 + 4);
        assert!(p.stack.is_empty());
    }

    #[test]
    fn interrupts_nest_under_the_interrupted_routine_and_end_on_iret() {
        let mut p = Profiler::new();
        call(&mut p, MAIN, F, 0xFE);
        let h = Loc::Kernel(0x1234);
        p.record(&Step { irq: Some((0xFFF0, h, 0xFB)), sp: 0xFA, ..step(h, 0xFA, 30) });
        exec(&mut p, h, 0xFE, 8); // iret
        exec(&mut p, F, 0xFE, 2);
        let t = p.routines();
        assert_eq!(t[&Key::Irq(0xFFF0, h)].self_cycles, 38);
        assert_eq!(p.irq_cycles(), 38);
        assert_eq!(p.stack.len(), 1);
        assert_eq!(t[&Key::Func(F)], stats(2, 40, 1));
    }

    #[test]
    fn syscall_gate_is_named_by_r7_and_survives_the_dispatcher_pop() {
        let mut p = Profiler::new();
        let gate = Loc::Kernel(SYSCALL_GATE);
        call(&mut p, MAIN, F, 0xFE); // call the stub
        exec(&mut p, F, 0xFC, 2); // pushw rr6
        p.record(&Step { r7: 0x1D, ..step(gate, 0xFC, 6) });
        exec(&mut p, Loc::Kernel(0x5D9E), 0xFE, 5); // dispatcher popw rr6
        exec(&mut p, Loc::Kernel(0x5000), 0xFE, 40);
        exec(&mut p, Loc::Kernel(0x5002), 0x100, 9); // ret to the stub's caller
        let t = p.routines();
        assert_eq!(t[&Key::Syscall(0x1D)], stats(54, 54, 1));
        assert_eq!(t[&Key::Func(F)], stats(8, 62, 1));
        assert!(p.stack.is_empty());
        assert_eq!(Symbols::default().key(Key::Syscall(0x1D)), "sys1D:draw_image");
    }

    #[test]
    fn halts_are_idle_and_frames_close_with_their_load() {
        let mut p = Profiler::new();
        call(&mut p, MAIN, F, 0xFE);
        p.record(&Step { halted: true, at: None, ..step(F, 0xFE, 30) });
        p.end_frame();
        exec(&mut p, F, 0xFE, 40);
        p.end_frame();
        assert_eq!(p.idle_cycles(), 30);
        let halt = p.children[&(p.current(), Key::Halt)];
        assert_eq!(p.nodes[halt].self_cycles, 30);
        let f: Vec<_> = p.frames().iter().copied().collect();
        assert_eq!(f, [
            FrameLoad { total: 40, idle: 30, irq: 0 },
            FrameLoad { total: 40, idle: 0, irq: 0 },
        ]);
        let s = p.frame_summary();
        assert_eq!((s.frames, s.never_halted, s.min, s.max), (2, 1, 0.25, 1.0));
    }

    #[test]
    fn not_counting_keeps_the_stack_but_no_cycles() {
        let mut p = Profiler::new();
        p.set_counting(false);
        call(&mut p, MAIN, F, 0xFE);
        exec(&mut p, F, 0xFE, 50);
        p.set_counting(true);
        exec(&mut p, F, 0xFE, 5);
        let t = p.routines();
        assert_eq!(t[&Key::Func(F)], stats(5, 5, 0));
        assert_eq!(p.total_cycles(), 5);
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
        s.parse("20:4010 main ; entry\n# comment\n").unwrap();
        assert_eq!(s.name(Loc::Cart(0, 0x40010)), "main");
        assert_eq!(s.name(Loc::Cart(0, 0x40014)), "main+4");
        assert_eq!(s.name(Loc::Kernel(0x40014)), "k:40014");
        assert!(s.parse("zz:1 x").is_err());
    }

    #[test]
    fn corrupt_and_oversized_symbol_files_are_refused_without_panicking() {
        let mut s = Symbols::default();
        for bad in ["20:", "20:4010", ":4010 x", "--:FFFFFFFFF x", "123:0 x", "k:\u{e9} x", "\0\0\0"] {
            assert!(s.parse(bad).is_err(), "{bad:?}");
        }
        // A file cut off mid-line is an error, not a panic.
        assert!(s.parse("20:4010 main\n20:40").is_err());
        let dir = std::env::temp_dir().join(format!("gc-core-sym-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.sym");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len(MAX_SYMBOL_FILE + 1).unwrap();
        assert!(s.load_file(&big).is_err());
        let not_text = dir.join("bin.sym");
        std::fs::write(&not_text, [0xFF, 0xFE, 0x00]).unwrap();
        assert!(s.load_file(&not_text).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
