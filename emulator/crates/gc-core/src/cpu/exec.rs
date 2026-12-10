//! SM8500 instruction interpreter. Semantics, operand order, side-effect order
//! and cycle counts follow MAME's `sm85ops.h` (BSD-3-Clause, Wilbert Pol) as the
//! reference model; this is an independent Rust implementation.

use super::flags::{B, C, D, H, I, S, V, Z};
use super::alu::*;
use super::{B2W, Bus, Cpu};

impl Cpu {
    #[inline]
    fn rb<Bs: Bus>(&self, bus: &mut Bs, a: u16) -> u8 {
        self.read_byte(bus, a)
    }

    #[inline]
    fn wb<Bs: Bus>(&mut self, bus: &mut Bs, a: u16, v: u8) {
        self.write_byte(bus, a, v)
    }

    #[inline]
    fn rw<Bs: Bus>(&self, bus: &mut Bs, a: u16) -> u16 {
        self.read_word(bus, a)
    }

    #[inline]
    fn ww<Bs: Bus>(&mut self, bus: &mut Bs, a: u16, v: u16) {
        self.write_word(bus, a, v)
    }

    #[inline]
    fn cyc_sp(&self, wide: u32, narrow: u32) -> u32 {
        if self.sp16() { wide } else { narrow }
    }

    fn push_pc<Bs: Bus>(&mut self, bus: &mut Bs) {
        let pc = self.pc;
        self.push(bus, pc as u8);
        self.push(bus, (pc >> 8) as u8);
    }

    /// `ARG_rr`: returns (r1, r2). Mode bits != 0 select the whole byte as r1.
    fn arg_rr<Bs: Bus>(&mut self, bus: &mut Bs) -> (u16, u8) {
        let b = self.fetch(bus);
        if b & 0xC0 == 0 {
            (((b >> 3) & 7) as u16, b & 7)
        } else {
            (b as u16, 0)
        }
    }

    /// `ARG_rmb`: byte pointer modes. Returns (effective address, reg, mode byte).
    fn arg_rmb<Bs: Bus>(&mut self, bus: &mut Bs) -> (u16, u16, u8) {
        let b = self.fetch(bus);
        let p = (b & 7) as u16;
        let ea = match b & 0xC0 {
            0x00 => self.rb(bus, p) as u16,
            0x40 => {
                let ea = self.rb(bus, p);
                self.wb(bus, p, ea.wrapping_add(1));
                ea as u16
            }
            0x80 => {
                let d = self.fetch(bus) as u16;
                if p != 0 {
                    d + self.rb(bus, p) as u16
                } else {
                    d
                }
            }
            _ => {
                // MAME-COMPAT: byte "-(r)" uses the old pointer value (post-decrement).
                let ea = self.rb(bus, p);
                self.wb(bus, p, ea.wrapping_sub(1));
                ea as u16
            }
        };
        (ea, ((b >> 3) & 7) as u16, b)
    }

    /// `ARG_rmw` (step 1) / `ARG_smw` (step 2): word pointer modes.
    /// Returns (effective address, register field 0..7, mode byte).
    fn arg_rmw<Bs: Bus>(&mut self, bus: &mut Bs, step: u16) -> (u16, u8, u8) {
        let b = self.fetch(bus);
        let p = B2W[(b & 7) as usize] as u16;
        let ea = match b & 0xC0 {
            0x00 => self.rw(bus, p),
            0x40 => {
                let ea = self.rw(bus, p);
                self.ww(bus, p, ea.wrapping_add(step));
                ea
            }
            0x80 => {
                let d = self.fetch_word(bus);
                if b & 7 != 0 {
                    d.wrapping_add(self.rw(bus, p))
                } else {
                    d
                }
            }
            _ => {
                let ea = self.rw(bus, p).wrapping_sub(step);
                self.ww(bus, p, ea);
                ea
            }
        };
        (ea, (b >> 3) & 7, b)
    }

    /// `ARG_riB`: bit address `$FFdd` or `dd + rN`. Returns (addr, bit mask, mode byte).
    fn arg_rib<Bs: Bus>(&mut self, bus: &mut Bs) -> (u16, u8, u8) {
        let b = self.fetch(bus);
        let mask = 1u8 << (b & 7);
        let d = self.fetch(bus) as u16;
        let addr = if b & 0x38 != 0 {
            d + self.rb(bus, ((b >> 3) & 7) as u16) as u16
        } else {
            0xFF00 + d
        };
        (addr, mask, b)
    }

    fn mark_unknown(&mut self, op: u8) {
        self.unknown_opcode = Some(op);
    }

    /// Executes `op` (already fetched). Returns the cycle count.
    #[expect(
        clippy::too_many_lines,
        reason = "the opcode table: one arm per opcode, read side by side with the data sheet"
    )]
    pub(super) fn execute<Bs: Bus>(&mut self, bus: &mut Bs, op: u8) -> u32 {
        match op {
            0x00..=0x0D => {
                let r = self.fetch(bus) as u16;
                let x = if op == 0 { 0 } else { self.rb(bus, r) };
                let res = unary8(&mut self.ps1, op, x);
                self.wb(bus, r, res);
                [4, 5, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 7][op as usize]
            }
            0x0E => {
                let r = self.fetch(bus) as u16;
                let v = self.rb(bus, r);
                self.push(bus, v);
                self.cyc_sp(12, 10)
            }
            0x0F => {
                let r = self.fetch(bus) as u16;
                let v = self.pop(bus);
                self.wb(bus, r, v);
                self.cyc_sp(9, 8)
            }
            0x10..=0x17 => {
                let (r1, r2) = self.arg_rr(bus);
                let (a, b) = (self.rb(bus, r1), self.rb(bus, r2 as u16));
                if let Some(res) = alu8(&mut self.ps1, op & 7, a, b) {
                    self.wb(bus, r1, res);
                }
                5
            }
            0x18 | 0x19 => {
                let r = self.fetch(bus) as u16;
                let d1 = self.rw(bus, r) as u32;
                let res = if op == 0x18 {
                    inc16(&mut self.ps1, d1)
                } else {
                    dec16(&mut self.ps1, d1)
                };
                self.ww(bus, r, res as u16);
                8
            }
            0x1A => {
                let (r1, sub) = self.arg_rr(bus);
                let s1 = self.rb(bus, r1) as u16;
                let x = if sub == 0 { 0 } else { self.rb(bus, s1) };
                let res = unary8(&mut self.ps1, sub, x);
                self.wb(bus, s1, res);
                [7, 8, 7, 7, 7, 7, 7, 6][sub as usize]
            }
            0x1B => {
                let (r1, sub) = self.arg_rr(bus);
                let s1 = self.rb(bus, r1) as u16;
                match sub {
                    6 => {
                        let v = self.rb(bus, s1);
                        self.push(bus, v);
                        self.cyc_sp(13, 8)
                    }
                    7 => {
                        let v = self.pop(bus);
                        self.wb(bus, s1, v);
                        self.cyc_sp(12, 11)
                    }
                    _ => {
                        let x = self.rb(bus, s1);
                        let res = unary8(&mut self.ps1, sub + 8, x);
                        self.wb(bus, s1, res);
                        [7, 7, 6, 6, 7, 9][sub as usize]
                    }
                }
            }
            0x1C | 0x1D => {
                let (addr, mask, b) = self.arg_rib(bus);
                let v = self.rb(bus, addr);
                let v = if op == 0x1C { v & !mask } else { v | mask };
                self.wb(bus, addr, v);
                if b & 0x38 != 0 { 8 } else { 12 }
            }
            0x1E => {
                let r = self.fetch(bus) as u16;
                let lo = self.rb(bus, r + 1);
                self.push(bus, lo);
                let hi = self.rb(bus, r);
                self.push(bus, hi);
                self.cyc_sp(12, 9)
            }
            0x1F => {
                let r = self.fetch(bus) as u16;
                let v = self.pop(bus);
                self.wb(bus, r, v);
                let v = self.pop(bus);
                self.wb(bus, r + 1, v);
                self.cyc_sp(12, 13)
            }
            0x20..=0x29 => {
                let (ea, reg, b) = self.arg_rmb(bus);
                match op {
                    0x28 => {
                        let v = self.rb(bus, ea);
                        self.wb(bus, reg, v);
                    }
                    0x29 => {
                        let v = self.rb(bus, reg);
                        self.wb(bus, ea, v);
                    }
                    _ => {
                        let (a, m) = (self.rb(bus, reg), self.rb(bus, ea));
                        if let Some(res) = alu8(&mut self.ps1, op & 7, a, m) {
                            self.wb(bus, reg, res);
                        }
                    }
                }
                let idx_reg = b & 7 != 0;
                match (op, b & 0xC0) {
                    (0x28, 0x00) => 6,
                    (0x28, 0x40) => 7,
                    (0x28, 0x80) => {
                        if idx_reg {
                            7
                        } else {
                            10
                        }
                    }
                    (0x28, _) => 8,
                    (0x29, 0x00 | 0x40) => 8,
                    (0x29, 0x80) => {
                        if idx_reg {
                            9
                        } else {
                            10
                        }
                    }
                    (0x29, _) => 9,
                    (_, 0x00) => 7,
                    (_, 0x40) => 8,
                    (_, 0x80) => {
                        if idx_reg {
                            8
                        } else {
                            10
                        }
                    }
                    _ => 9,
                }
            }
            0x2A | 0x2B => {
                let (addr, mask, b) = self.arg_rib(bus);
                let d = self.fetch(bus);
                let bit = self.rb(bus, addr) & mask != 0;
                let mut cycles = if bit == (op == 0x2B) {
                    self.pc = rel(self.pc, d);
                    14
                } else {
                    10
                };
                if b & 0x38 == 0 {
                    cycles += 2;
                }
                cycles
            }
            0x2C => {
                let r = self.fetch(bus) as u16;
                let v = self.rw(bus, r);
                let v = if v & 0x80 != 0 {
                    v | 0xFF00
                } else {
                    v & 0x00FF
                };
                self.ww(bus, r, v);
                6
            }
            0x2D | 0x3D => {
                // MAME-COMPAT: unknown opcode, treated as a 1-byte no-op.
                self.mark_unknown(op);
                4
            }
            0x2E => {
                self.ps0 = self.fetch(bus);
                4
            }
            0x2F => {
                let r = self.fetch(bus) as u16;
                let mask = self.fetch(bus);
                self.ps1 &= !V;
                if self.rb(bus, r) & mask == 0 {
                    self.ps1 |= Z;
                } else {
                    self.ps1 &= !Z;
                }
                6
            }
            0x30..=0x39 => {
                let (ea, reg, b) = self.arg_rmw(bus, 1);
                let reg = reg as u16;
                match op {
                    0x38 => {
                        let v = self.rb(bus, ea);
                        self.wb(bus, reg, v);
                    }
                    0x39 => {
                        let v = self.rb(bus, reg);
                        self.wb(bus, ea, v);
                    }
                    _ => {
                        let (a, m) = (self.rb(bus, reg), self.rb(bus, ea));
                        if let Some(res) = alu8(&mut self.ps1, op & 7, a, m) {
                            self.wb(bus, reg, res);
                        }
                    }
                }
                match b & 0xC0 {
                    0x00 => 8,
                    0x40 | 0xC0 => 13,
                    _ => {
                        if b & 7 != 0 {
                            11
                        } else {
                            15
                        }
                    }
                }
            }
            0x3A | 0x3B => {
                let (ea, reg, b) = self.arg_rmw(bus, 2);
                let reg = B2W[reg as usize] as u16;
                if op == 0x3A {
                    let v = self.rw(bus, ea);
                    self.ww(bus, reg, v);
                } else {
                    let v = self.rw(bus, reg);
                    self.ww(bus, ea, v);
                }
                match b & 0xC0 {
                    0x00 => 11,
                    0x40 | 0xC0 => 16,
                    _ => {
                        if b & 7 != 0 {
                            18
                        } else {
                            14
                        }
                    }
                }
            }
            0x3C => {
                let b = self.fetch(bus);
                let (r1, r2) = if b & 0xC0 == 0 {
                    (
                        B2W[((b >> 3) & 7) as usize] as u16,
                        B2W[(b & 7) as usize] as u16,
                    )
                } else {
                    (b as u16, 0)
                };
                let v = self.rw(bus, r2);
                self.ww(bus, r1, v);
                7
            }
            0x3E | 0x3F => {
                let b = self.fetch(bus);
                let target = match b & 0xC0 {
                    0x00 => self.rw(bus, B2W[(b & 7) as usize] as u16),
                    0x40 => {
                        let mut a = self.fetch_word(bus);
                        if b & 0x38 != 0 {
                            a = a.wrapping_add(self.rb(bus, ((b >> 3) & 7) as u16) as u16);
                        }
                        self.rw(bus, a)
                    }
                    // MAME-COMPAT: undefined modes jump to 0.
                    _ => 0,
                };
                if op == 0x3F {
                    self.push_pc(bus);
                }
                self.pc = target;
                match (op, b & 0xC0) {
                    (0x3E, 0x00) => 7,
                    (0x3E, 0x40) => {
                        if b & 0x38 != 0 {
                            19
                        } else {
                            15
                        }
                    }
                    (0x3F, 0x00) => self.cyc_sp(14, 11),
                    (0x3F, 0x40) => {
                        if b & 0x38 != 0 {
                            self.cyc_sp(26, 23)
                        } else {
                            self.cyc_sp(22, 19)
                        }
                    }
                    _ => 4,
                }
            }
            0x40..=0x48 => {
                let src = self.fetch(bus) as u16;
                let dst = self.fetch(bus) as u16;
                if op == 0x48 {
                    let v = self.rb(bus, src);
                    self.wb(bus, dst, v);
                } else {
                    let (a, b) = (self.rb(bus, dst), self.rb(bus, src));
                    if let Some(res) = alu8(&mut self.ps1, op & 7, a, b) {
                        self.wb(bus, dst, res);
                    }
                }
                6
            }
            0x49 => {
                let target = self.fetch_word(bus);
                self.push_pc(bus);
                self.pc = target;
                self.cyc_sp(12, 10)
            }
            0x4A => {
                let src = self.fetch(bus) as u16;
                let dst = self.fetch(bus) as u16;
                let v = self.rw(bus, src);
                self.ww(bus, dst, v);
                8
            }
            0x4B => {
                let dst = self.fetch(bus) as u16;
                let v = self.fetch_word(bus);
                self.ww(bus, dst, v);
                9
            }
            0x4C | 0x4D => {
                let src = self.fetch(bus);
                let dst = self.fetch(bus) as u16;
                let m = if op == 0x4C {
                    self.rb(bus, src as u16)
                } else {
                    src
                };
                // MAME-COMPAT: multiplicand is the low byte (dst|1); odd dst unverified.
                let res = (self.rb(bus, dst | 1) as u32 * m as u32) & 0xFFFF;
                self.ww(bus, dst, res as u16);
                self.ps1 &= !(Z | V);
                set(&mut self.ps1, Z, res == 0);
                24
            }
            0x4E => {
                let b = self.fetch(bus);
                let r = self.fetch(bus) as u16;
                let mask = 1u8 << (b & 7);
                match b & 0xC0 {
                    0x40 => {
                        let v = self.rb(bus, r);
                        let v = if self.ps1 & B != 0 {
                            v | mask
                        } else {
                            v & !mask
                        };
                        self.wb(bus, r, v);
                    }
                    0x00 => {
                        self.ps1 &= C | S | D | H | I;
                        if self.rb(bus, r) & mask != 0 {
                            self.ps1 |= B;
                        } else {
                            self.ps1 |= Z;
                        }
                    }
                    _ => {}
                }
                6
            }
            0x4F => {
                let b = self.fetch(bus);
                let r = self.fetch(bus) as u16;
                let s1 = self.rb(bus, r) & (1 << (b & 7));
                let s2 = ((self.ps1 & B) >> 1) << (b & 7);
                match b & 0xC0 {
                    0x00 => {
                        self.ps1 &= !(Z | V);
                        set(&mut self.ps1, Z, s1 == s2);
                    }
                    mode => {
                        self.ps1 &= !(Z | V | B);
                        let res = match mode {
                            0x40 => s1 & s2,
                            0x80 => s1 | s2,
                            _ => s1 ^ s2,
                        };
                        self.ps1 |= if res != 0 { B } else { Z };
                    }
                }
                6
            }
            0x50..=0x58 => {
                let imm = self.fetch(bus);
                let dst = self.fetch(bus) as u16;
                if op == 0x58 {
                    self.wb(bus, dst, imm);
                } else {
                    let a = self.rb(bus, dst);
                    if let Some(res) = alu8(&mut self.ps1, op & 7, a, imm) {
                        self.wb(bus, dst, res);
                    }
                }
                6
            }
            0x59 | 0xF2..=0xF7 => {
                self.mark_unknown(op);
                2
            }
            0x5A => {
                let b = self.fetch(bus);
                let mut val = self.fetch(bus);
                let p = (b & 7) as u16;
                let mut cycles = 7;
                let addr = match b & 0xC0 {
                    0x00 => self.rb(bus, p) as u16,
                    0x40 => self.rb(bus, p) as u16,
                    0x80 => {
                        let off = val as u16;
                        val = self.fetch(bus);
                        cycles += 4;
                        off + self.rb(bus, p) as u16
                    }
                    _ => {
                        let a = (self.rb(bus, p) as u16).wrapping_sub(1);
                        self.wb(bus, p, a as u8);
                        a
                    }
                };
                let m = self.rb(bus, addr);
                sub8(&mut self.ps1, m as u32, val as u32, 0, true);
                if b & 0xC0 == 0x40 {
                    self.wb(bus, p, (addr as u8).wrapping_add(1));
                }
                cycles
            }
            0x5B => {
                let b = self.fetch(bus);
                let mut val = self.fetch(bus);
                let p = (b & 7) as u16;
                let mut cycles = 6;
                match b & 0xC0 {
                    0x00 => {
                        // MAME-COMPAT: double indirection (writes to [[rP]]).
                        let s1 = self.rb(bus, p) as u16;
                        let a = self.rb(bus, s1) as u16;
                        self.wb(bus, a, val);
                    }
                    0x40 => {
                        let a = self.rb(bus, p);
                        self.wb(bus, a as u16, val);
                        self.wb(bus, p, a.wrapping_add(1));
                    }
                    0x80 => {
                        let off = val as u16;
                        val = self.fetch(bus);
                        cycles += 4;
                        let s1 = off + self.rb(bus, p) as u16;
                        let a = self.rb(bus, s1) as u16;
                        self.wb(bus, a, val);
                    }
                    _ => {
                        let a = (self.rb(bus, p) as u16).wrapping_sub(1);
                        self.wb(bus, p, a as u8);
                        let t = self.rb(bus, a) as u16;
                        self.wb(bus, t, val);
                    }
                }
                cycles
            }
            0x5C => {
                let src = self.fetch(bus) as u16;
                let dst = self.fetch(bus) as u16;
                self.ps1 &= !(Z | V);
                let divisor = self.rb(bus, src + 1) as u16;
                let div = self.rw(bus, dst);
                if let Some(q) = div.checked_div(divisor) {
                    self.wb(bus, src, (div % divisor) as u8);
                    self.ww(bus, dst, q);
                    set(&mut self.ps1, Z, q == 0);
                } else {
                    self.ps1 |= V;
                }
                47
            }
            0x5D => {
                let imm = self.fetch(bus) as u16;
                let dst = self.fetch(bus) as u16;
                self.ps1 &= !(Z | V);
                if let Some(q) = self.rw(bus, dst).checked_div(imm) {
                    self.ww(bus, dst, q);
                    set(&mut self.ps1, Z, q == 0);
                } else {
                    self.ps1 |= V;
                }
                44
            }
            0x5E | 0x5F => {
                let dst = self.fetch(bus) as u16;
                let mask = self.fetch(bus);
                let x = self.fetch(bus);
                let src = if op == 0x5E {
                    self.rb(bus, x as u16)
                } else {
                    x
                };
                let v = (self.rb(bus, dst) & mask) | src;
                self.wb(bus, dst, v);
                if op == 0x5E { 9 } else { 8 }
            }
            0x60..=0x67 => {
                let src = self.fetch(bus) as u16;
                let dst = self.fetch(bus) as u16;
                let (a, b) = (self.rw(bus, dst), self.rw(bus, src));
                if let Some(res) = alu16(&mut self.ps1, op & 7, a, b) {
                    self.ww(bus, dst, res);
                }
                [9, 10, 10, 10, 10, 14, 14, 14][(op & 7) as usize]
            }
            0x68..=0x6F => {
                let dst = self.fetch(bus) as u16;
                let imm = self.fetch_word(bus);
                let a = self.rw(bus, dst);
                if let Some(res) = alu16(&mut self.ps1, op & 7, a, imm) {
                    self.ww(bus, dst, res);
                }
                [9, 10, 10, 10, 10, 13, 13, 13][(op & 7) as usize]
            }
            0x70..=0x77 => {
                let d = self.fetch(bus);
                let target = rel(self.pc, d);
                let r = (op & 7) as u16;
                let v = self.rb(bus, r).wrapping_sub(1);
                self.wb(bus, r, v);
                if v != 0 {
                    self.pc = target;
                    10
                } else {
                    6
                }
            }
            0x78..=0x7F => {
                let v = self.fetch_word(bus);
                self.ww(bus, B2W[(op & 7) as usize] as u16, v);
                6
            }
            0x80..=0x8F => {
                let r = self.fetch(bus) as u16;
                let d = self.fetch(bus);
                let target = rel(self.pc, d);
                let bit = self.rb(bus, r) & (1 << (op & 7)) != 0;
                if bit == (op >= 0x88) {
                    self.pc = target;
                    10
                } else {
                    6
                }
            }
            0x90..=0x9F => {
                let target = self.fetch_word(bus);
                if condition(self.ps1, op) {
                    self.pc = target;
                }
                6
            }
            0xA0..=0xAF => {
                let r = self.fetch(bus) as u16;
                let mask = 1u8 << (op & 7);
                let v = self.rb(bus, r);
                let v = if op < 0xA8 { v & !mask } else { v | mask };
                self.wb(bus, r, v);
                4
            }
            0xB0..=0xB7 => {
                let r = self.fetch(bus) as u16;
                let v = self.rb(bus, r);
                self.wb(bus, (op & 7) as u16, v);
                4
            }
            0xB8..=0xBF => {
                let r = self.fetch(bus) as u16;
                let v = self.rb(bus, (op & 7) as u16);
                self.wb(bus, r, v);
                4
            }
            0xC0..=0xC7 => {
                let v = self.fetch(bus);
                self.wb(bus, (op & 7) as u16, v);
                4
            }
            0xC8..=0xCF => {
                let v = self.fetch(bus);
                self.wb(bus, 0x10 + (op & 7) as u16, v);
                4
            }
            0xD0..=0xDF => {
                let d = self.fetch(bus);
                if condition(self.ps1, op) {
                    self.pc = rel(self.pc, d);
                    8
                } else {
                    4
                }
            }
            0xE0..=0xEF => {
                let lo = self.fetch(bus) as u16;
                let target = 0x1000 + ((op as u16 & 0x0F) << 8) + lo;
                self.push_pc(bus);
                self.pc = target;
                self.cyc_sp(12, 9)
            }
            // STOP: MAME does not model the clock change or the sleep.
            0xF0 => 2,
            0xF1 => {
                self.halted = true;
                2
            }
            0xF8 => {
                let hi = self.pop(bus) as u16;
                let lo = self.pop(bus) as u16;
                self.pc = (hi << 8) | lo;
                self.cyc_sp(10, 8)
            }
            0xF9 => {
                self.irq_depth = self.irq_depth.saturating_sub(1);
                self.ps1 = self.pop(bus);
                let hi = self.pop(bus) as u16;
                let lo = self.pop(bus) as u16;
                self.pc = (hi << 8) | lo;
                self.cyc_sp(12, 10)
            }
            0xFA => {
                self.ps1 &= !C;
                2
            }
            0xFB => {
                self.ps1 ^= C;
                2
            }
            0xFC => {
                self.ps1 |= C;
                2
            }
            0xFD => {
                self.ps1 |= I;
                2
            }
            0xFE => {
                self.ps1 &= !I;
                2
            }
            0xFF => 2,
        }
    }
}
