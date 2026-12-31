//! Sharp SM8500 CPU core (the CPU inside the Game.com's SM8521 microcontroller).
//!
//! Behaviour intentionally mirrors MAME's `sm8500` core so that traces can be
//! diffed instruction-by-instruction. Places where MAME's behaviour is suspected
//! to differ from real hardware are marked `MAME-COMPAT:` and listed in
//! `docs/mame-compat.md`.

mod alu;
mod decode;
mod disasm;
mod exec;
#[cfg(test)]
mod tests;

pub use decode::{Flow, Instr, MAX_INSTR_LEN, decode, instr_len};
pub use disasm::{disasm, format_instr};

use crate::regs;

/// Memory bus as seen by the CPU. Addresses 0x00-0x0F are intercepted by the
/// CPU (register file) for reads; writes go to both the register file and the bus.
pub trait Bus {
    fn read(&mut self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, val: u8);
    /// Side-effect-free read for debuggers/disassemblers.
    fn peek(&self, addr: u16) -> u8;
    /// [`Self::read`] for one of the CPU's own control registers (`IE0`-`IR1`,
    /// `SYS`, `SPH`-`PS1`), which every step reads several of. A bus on which
    /// they are plain RAM can skip its address decoding.
    #[inline(always)]
    fn read_control(&mut self, addr: u16) -> u8 {
        self.read(addr)
    }
    /// [`Self::write`] for one of the same registers.
    #[inline(always)]
    fn write_control(&mut self, addr: u16, val: u8) {
        self.write(addr, val);
    }
}

pub mod flags {
    pub const C: u8 = 0x80;
    pub const Z: u8 = 0x40;
    pub const S: u8 = 0x20;
    pub const V: u8 = 0x10;
    pub const D: u8 = 0x08;
    pub const H: u8 = 0x04;
    pub const B: u8 = 0x02;
    pub const I: u8 = 0x01;
}

/// Interrupt input lines, numbered as in MAME (processing order = priority).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Irq {
    Ill = 0,
    Dma = 1,
    Tim0 = 2,
    Ext = 3,
    Uart = 4,
    Lcdc = 5,
    Tim1 = 6,
    Ck = 7,
    Pio = 8,
    Wdt = 9,
    Nmi = 10,
}

impl Irq {
    /// The IR0/IR1 request bit for this line: (register, mask).
    pub(crate) fn request_bit(self) -> Option<(u16, u8)> {
        Some(match self {
            Irq::Dma => (regs::IR0, 0x80),
            Irq::Tim0 => (regs::IR0, 0x40),
            Irq::Ext => (regs::IR0, 0x10),
            Irq::Uart => (regs::IR0, 0x08),
            Irq::Lcdc => (regs::IR0, 0x01),
            Irq::Tim1 => (regs::IR1, 0x40),
            Irq::Ck => (regs::IR1, 0x10),
            Irq::Pio => (regs::IR1, 0x04),
            Irq::Ill | Irq::Wdt | Irq::Nmi => return None,
        })
    }
}

pub const B2W: [u8; 8] = [0, 8, 2, 10, 4, 12, 6, 14];
pub const REGISTER_RAM_SIZE: usize = 0x108;
pub const RESET_PC: u16 = 0x1020;

/// Result of a single [`Cpu::step`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StepInfo {
    pub cycles: u32,
    /// The CPU was halted for this step (no instruction executed).
    pub halted: bool,
    /// An interrupt vector was taken before this step's instruction.
    pub took_interrupt: Option<u16>,
    /// An opcode with unknown semantics (2D, 3D, 59, F2-F7) was executed.
    pub unknown_opcode: Option<u8>,
}

#[derive(Clone)]
pub struct Cpu {
    pub pc: u16,
    /// Cached stack pointer (canonical copy lives in SPH/SPL on the bus).
    pub sp: u16,
    pub sys: u8,
    pub ps0: u8,
    pub ps1: u8,
    /// Banked register file; r0-r15 are at `(PS0 & 0xF8) + n`.
    pub reg_ram: [u8; REGISTER_RAM_SIZE],
    /// Pending interrupt lines (bit n = [`Irq`] n), MAME's IFLAGS.
    pub iflags: u16,
    pub halted: bool,
    /// PC of the most recently executed instruction.
    pub last_pc: u16,
    /// Register bank currently mirrored to bus 0x00-0x0F.
    pub(crate) mirror_base: Option<u8>,
    unknown_opcode: Option<u8>,
    /// Hardware interrupt model: maskable requests stay latched in IR0/IR1
    /// until accepted (which clears the bit) or cleared by software, instead
    /// of being dropped while masked (MAME).
    pub irq_latch: bool,
    /// Interrupts taken and not yet returned from with `iret`.
    pub irq_depth: u8,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        Cpu {
            pc: RESET_PC,
            sp: 0,
            sys: 0,
            ps0: 0,
            ps1: 0,
            reg_ram: [0; REGISTER_RAM_SIZE],
            iflags: 0,
            halted: false,
            last_pc: RESET_PC,
            mirror_base: None,
            unknown_opcode: None,
            irq_latch: true,
            irq_depth: 0,
        }
    }

    /// Equivalent of MAME's `device_reset`.
    pub fn reset<B: Bus>(&mut self, bus: &mut B) {
        self.reg_ram = [0; REGISTER_RAM_SIZE];
        self.pc = RESET_PC;
        self.last_pc = RESET_PC;
        self.halted = false;
        self.iflags = 0;
        self.irq_depth = 0;
        self.mirror_base = None;
        self.write_word(bus, regs::IE0, 0);
        self.write_word(bus, regs::IR0, 0);
        self.write_word(bus, regs::P0, 0xFFFF);
        self.write_word(bus, regs::P2, 0xFF00);
        self.write_byte(bus, regs::SYS, 0);
        self.write_byte(bus, regs::CKC, 0);
        self.write_byte(bus, regs::PS1, 0);
        self.write_byte(bus, regs::URTT, 0xFF);
        self.write_byte(bus, regs::URTS, 0x42);
        self.write_byte(bus, regs::WDTC, 0x38);
    }

    #[inline]
    fn reg_index(&self, addr: u16) -> usize {
        addr as usize + (self.ps0 & 0xF8) as usize
    }

    /// CPU-view byte read (register file for 0x00-0x0F).
    #[inline]
    pub fn read_byte<B: Bus>(&self, bus: &mut B, addr: u16) -> u8 {
        if addr < 0x10 {
            self.reg_ram[self.reg_index(addr)]
        } else {
            bus.read(addr)
        }
    }

    /// Side-effect-free CPU-view read.
    #[inline]
    pub fn peek_byte<B: Bus>(&self, bus: &B, addr: u16) -> u8 {
        if addr < 0x10 {
            self.reg_ram[self.reg_index(addr)]
        } else {
            bus.peek(addr)
        }
    }

    #[inline]
    pub fn read_word<B: Bus>(&self, bus: &mut B, addr: u16) -> u16 {
        let hi = self.read_byte(bus, addr) as u16;
        let lo = self.read_byte(bus, addr.wrapping_add(1)) as u16;
        (hi << 8) | lo
    }

    pub fn peek_word<B: Bus>(&self, bus: &B, addr: u16) -> u16 {
        let hi = self.peek_byte(bus, addr) as u16;
        let lo = self.peek_byte(bus, addr.wrapping_add(1)) as u16;
        (hi << 8) | lo
    }

    /// CPU-view byte write, including the side effects on cached control registers.
    pub fn write_byte<B: Bus>(&mut self, bus: &mut B, addr: u16, val: u8) {
        if addr < 0x10 {
            let i = self.reg_index(addr);
            self.reg_ram[i] = val;
        }
        bus.write(addr, val);
        match addr {
            regs::SYS => self.sys = val,
            regs::SPH | regs::SPL => self.load_sp(bus),
            regs::PS0 => {
                self.ps0 = val;
                self.refresh_mirror(bus);
            }
            regs::PS1 => self.ps1 = val,
            _ => {}
        }
    }

    #[inline]
    pub fn write_word<B: Bus>(&mut self, bus: &mut B, addr: u16, val: u16) {
        self.write_byte(bus, addr, (val >> 8) as u8);
        self.write_byte(bus, addr.wrapping_add(1), val as u8);
    }

    /// MAME copies the active register bank to bus 0x00-0x0F on every PS0 write.
    /// We only do it when the bank changes, which is observably identical
    /// because every CPU write to 0x00-0x0F already updates both copies.
    #[inline(always)]
    fn refresh_mirror<B: Bus>(&mut self, bus: &mut B) {
        let base = self.ps0 & 0xF8;
        if self.mirror_base != Some(base) {
            self.copy_mirror(bus, base);
        }
    }

    /// Copies register bank `base` to bus 0x00-0x0F.
    #[cold]
    #[inline(never)]
    fn copy_mirror<B: Bus>(&mut self, bus: &mut B, base: u8) {
        self.mirror_base = Some(base);
        for i in 0..16u16 {
            bus.write(i, self.reg_ram[base as usize + i as usize]);
        }
    }

    #[inline]
    fn load_sp<B: Bus>(&mut self, bus: &mut B) {
        self.sp = bus.read_control(regs::SPL) as u16;
        if self.sys & 0x40 != 0 {
            self.sp |= (bus.read_control(regs::SPH) as u16) << 8;
        }
    }

    #[inline]
    pub fn sp16(&self) -> bool {
        self.sys & 0x40 != 0
    }

    fn push<B: Bus>(&mut self, bus: &mut B, val: u8) {
        self.sp = self.sp.wrapping_sub(1);
        if !self.sp16() {
            self.sp &= 0xFF;
        }
        let sp = self.sp;
        self.write_byte(bus, sp, val);
    }

    fn pop<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let v = self.read_byte(bus, self.sp);
        self.sp = self.sp.wrapping_add(1);
        if !self.sp16() {
            self.sp &= 0xFF;
        }
        v
    }

    /// Word register pair `rrN` value (N even, 0..=14) in the current bank.
    pub fn rr(&self, n: u8) -> u16 {
        let i = (self.ps0 & 0xF8) as usize + n as usize;
        ((self.reg_ram[i] as u16) << 8) | self.reg_ram[i + 1] as u16
    }

    /// Byte register `rN` (0..=15) in the current bank.
    pub fn r(&self, n: u8) -> u8 {
        self.reg_ram[(self.ps0 & 0xF8) as usize + n as usize]
    }

    pub fn set_r(&mut self, n: u8, value: u8) {
        self.reg_ram[(self.ps0 & 0xF8) as usize + n as usize] = value;
    }

    /// Asserts or clears an interrupt input line (MAME `execute_set_input`).
    pub fn set_irq<B: Bus>(&mut self, bus: &mut B, line: Irq, assert: bool) {
        let bit = 1u16 << line as u8;
        let mut ir0 = bus.read_control(regs::IR0);
        let mut ir1 = bus.read_control(regs::IR1);
        let req = line.request_bit();
        if assert {
            self.iflags |= bit;
            match req {
                Some((regs::IR0, m)) => ir0 |= m,
                Some((_, m)) => ir1 |= m,
                None => {}
            }
        } else {
            self.iflags &= !bit;
            match req {
                Some((regs::IR0, m)) => ir0 &= !m,
                Some((_, m)) => ir1 &= !m,
                None => {}
            }
        }
        bus.write_control(regs::IR0, ir0);
        bus.write_control(regs::IR1, ir1);
    }

    fn take_interrupt<B: Bus>(&mut self, bus: &mut B, vector: u16) {
        self.load_sp(bus);
        self.sys = bus.read_control(regs::SYS);
        self.ps1 = bus.read_control(regs::PS1);
        let pc = self.pc;
        self.push(bus, pc as u8);
        self.push(bus, (pc >> 8) as u8);
        let ps1 = self.ps1;
        self.push(bus, ps1);
        self.ps1 &= !flags::I;
        self.irq_depth = self.irq_depth.saturating_add(1);
        bus.write_control(regs::PS1, self.ps1);
        bus.write_control(regs::SPL, self.sp as u8);
        if self.sp16() {
            bus.write_control(regs::SPH, (self.sp >> 8) as u8);
        }
        self.pc = self.read_word(bus, vector);
    }

    /// Takes a pending interrupt. Returns the last vector taken, if any.
    #[inline(always)]
    fn process_interrupts<B: Bus>(&mut self, bus: &mut B) -> Option<u16> {
        if self.irq_latch {
            // Nearly every step: nothing requested and enabled.
            if self.iflags == 0
                && bus.read_control(regs::IR0) & bus.read_control(regs::IE0) & 0xD9 == 0
                && bus.read_control(regs::IR1) & bus.read_control(regs::IE1) & 0x54 == 0
            {
                return None;
            }
            return self.process_latched_interrupts(bus);
        }
        self.process_edge_interrupts(bus)
    }

    /// MAME `process_interrupts`: edge-style, a masked request is dropped from
    /// IFLAGS (its IR bit stays set). Out of line, like the other slow paths
    /// of a step: inlined, they make every instruction save the registers
    /// they use.
    #[inline(never)]
    fn process_edge_interrupts<B: Bus>(&mut self, bus: &mut B) -> Option<u16> {
        if self.iflags == 0 {
            return None;
        }
        let mut taken = None;
        for line in 0..11u8 {
            if self.iflags & (1 << line) == 0 {
                continue;
            }
            self.halted = false;
            let ie0 = bus.read_control(regs::IE0);
            let ie1 = bus.read_control(regs::IE1);
            let mut ir0 = bus.read_control(regs::IR0);
            let mut ir1 = bus.read_control(regs::IR1);
            self.ps0 = bus.read_control(regs::PS0);
            self.ps1 = bus.read_control(regs::PS1);
            let ie = self.ps1 & flags::I != 0;
            let level = self.ps0 & 0x07;
            // (request register is IR0?, request mask, enable mask, max level, vector)
            let masked: Option<(bool, u8, u8, u8, u16)> = match line {
                1 => Some((true, 0x80, ie0 & 0x80, 8, 0x1000)),
                2 => Some((true, 0x40, ie0 & 0x40, 8, 0x1002)),
                3 => Some((true, 0x10, ie0 & 0x10, 7, 0x1006)),
                4 => Some((true, 0x08, ie0 & 0x08, 6, 0x1008)),
                5 => Some((true, 0x01, ie0 & 0x01, 5, 0x100E)),
                6 => Some((false, 0x40, ie1 & 0x40, 4, 0x1012)),
                7 => Some((false, 0x10, ie1 & 0x10, 3, 0x1016)),
                8 => Some((false, 0x04, ie1 & 0x04, 2, 0x101A)),
                _ => None,
            };
            match masked {
                None => {
                    let vector = if line == Irq::Wdt as u8 {
                        0x101C
                    } else {
                        0x101E
                    };
                    self.take_interrupt(bus, vector);
                    taken = Some(vector);
                }
                Some((is_ir0, req, enabled, max_level, vector)) => {
                    if is_ir0 {
                        ir0 |= req;
                    } else {
                        ir1 |= req;
                    }
                    if enabled != 0 && level < max_level && ie {
                        // take_interrupt reads IR0/IR1 implicitly via the bus, so
                        // the request bits are written back afterwards like MAME.
                        self.take_interrupt(bus, vector);
                        taken = Some(vector);
                    }
                }
            }
            self.iflags &= !(1 << line);
            bus.write_control(regs::IR0, ir0);
            bus.write_control(regs::IR1, ir1);
        }
        taken
    }

    /// Hardware model: IR0/IR1 are the pending requests. A request enabled in
    /// IE0/IE1 wakes HALT; it is accepted (clearing its IR bit) once the I flag
    /// and the PS0 level allow it. At most one vector is taken per step.
    #[inline(never)]
    fn process_latched_interrupts<B: Bus>(&mut self, bus: &mut B) -> Option<u16> {
        // Non-maskable lines (0, 9, 10) still come from IFLAGS.
        const NMI_MASK: u16 = 0x0601;
        if self.iflags & NMI_MASK != 0 {
            let line = (self.iflags & NMI_MASK).trailing_zeros() as u8;
            self.iflags &= !(1 << line);
            self.halted = false;
            let vector = if line == Irq::Wdt as u8 {
                0x101C
            } else {
                0x101E
            };
            self.take_interrupt(bus, vector);
            return Some(vector);
        }
        self.iflags = 0;
        let ir0 = bus.read_control(regs::IR0);
        let ir1 = bus.read_control(regs::IR1);
        let ready0 = ir0 & bus.read_control(regs::IE0) & 0xD9;
        let ready1 = ir1 & bus.read_control(regs::IE1) & 0x54;
        if ready0 == 0 && ready1 == 0 {
            return None;
        }
        self.halted = false;
        self.ps0 = bus.read_control(regs::PS0);
        self.ps1 = bus.read_control(regs::PS1);
        if self.ps1 & flags::I == 0 {
            return None;
        }
        let level = self.ps0 & 0x07;
        // (is IR0, request mask, max level, vector), in priority order.
        const LINES: [(bool, u8, u8, u16); 8] = [
            (true, 0x80, 8, 0x1000),
            (true, 0x40, 8, 0x1002),
            (true, 0x10, 7, 0x1006),
            (true, 0x08, 6, 0x1008),
            (true, 0x01, 5, 0x100E),
            (false, 0x40, 4, 0x1012),
            (false, 0x10, 3, 0x1016),
            (false, 0x04, 2, 0x101A),
        ];
        for (is_ir0, req, max_level, vector) in LINES {
            let ready = if is_ir0 { ready0 } else { ready1 };
            if ready & req == 0 || level >= max_level {
                continue;
            }
            if is_ir0 {
                bus.write_control(regs::IR0, ir0 & !req);
            } else {
                bus.write_control(regs::IR1, ir1 & !req);
            }
            self.take_interrupt(bus, vector);
            return Some(vector);
        }
        None
    }

    /// Takes in the control registers before an instruction executes.
    #[inline(always)]
    fn load_control<B: Bus>(&mut self, bus: &mut B) {
        self.sys = bus.read_control(regs::SYS);
        self.ps0 = bus.read_control(regs::PS0);
        self.ps1 = bus.read_control(regs::PS1);
        self.load_sp(bus);
        self.unknown_opcode = None;
    }

    /// Puts the control registers back on the bus after an instruction.
    #[inline(always)]
    fn store_control<B: Bus>(&mut self, bus: &mut B) {
        if self.sp16() {
            bus.write_control(regs::SPH, (self.sp >> 8) as u8);
        }
        bus.write_control(regs::SPL, self.sp as u8);
        bus.write_control(regs::PS0, self.ps0);
        self.refresh_mirror(bus);
        bus.write_control(regs::PS1, self.ps1);
    }

    /// Executes one instruction (or one 4-cycle halt slice).
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> StepInfo {
        let took_interrupt = self.process_interrupts(bus);
        if self.halted {
            return StepInfo {
                cycles: 4,
                halted: true,
                took_interrupt,
                unknown_opcode: None,
            };
        }
        self.last_pc = self.pc;
        let op = self.fetch(bus);
        self.load_control(bus);
        let cycles = self.execute(bus, op);
        self.store_control(bus);
        StepInfo {
            cycles,
            halted: false,
            took_interrupt,
            unknown_opcode: self.unknown_opcode,
        }
    }

    pub(crate) fn step_with_opcode<B, F>(
        &mut self,
        bus: &mut B,
        opcode: u8,
        before_execute: F,
    ) -> StepInfo
    where
        B: Bus,
        F: FnOnce(&mut Self, &mut B),
    {
        let took_interrupt = self.process_interrupts(bus);
        if self.halted {
            return StepInfo {
                cycles: 4,
                halted: true,
                took_interrupt,
                unknown_opcode: None,
            };
        }

        self.last_pc = self.pc;
        self.load_control(bus);
        let op = if took_interrupt.is_some() {
            self.fetch(bus)
        } else {
            before_execute(self, bus);
            opcode
        };
        let cycles = self.execute(bus, op);
        self.store_control(bus);
        StepInfo {
            cycles,
            halted: false,
            took_interrupt,
            unknown_opcode: self.unknown_opcode,
        }
    }

    pub(crate) fn step_waiting(&mut self, bus: &mut impl Bus) -> StepInfo {
        let took_interrupt = self.process_interrupts(bus);
        if took_interrupt.is_none() {
            self.halted = true;
            return StepInfo {
                cycles: 4,
                halted: true,
                took_interrupt,
                unknown_opcode: None,
            };
        }

        self.last_pc = self.pc;
        let op = self.fetch(bus);
        self.load_control(bus);
        let cycles = self.execute(bus, op);
        self.store_control(bus);
        StepInfo {
            cycles,
            halted: false,
            took_interrupt,
            unknown_opcode: self.unknown_opcode,
        }
    }

    #[inline]
    fn fetch<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let v = self.read_byte(bus, self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    #[inline]
    fn fetch_word<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let v = self.read_word(bus, self.pc);
        self.pc = self.pc.wrapping_add(2);
        v
    }

    /// Decodes the instruction at `addr` without side effects.
    pub fn decode_at<B: Bus>(&self, bus: &B, addr: u16) -> Instr {
        decode(addr, |a| self.peek_byte(bus, a))
    }

    pub fn flags_string(&self) -> String {
        const NAMES: [char; 8] = ['C', 'Z', 'S', 'V', 'D', 'H', 'B', 'I'];
        (0..8)
            .map(|i| {
                if self.ps1 & (0x80 >> i) != 0 {
                    NAMES[i]
                } else {
                    '.'
                }
            })
            .collect()
    }
}
