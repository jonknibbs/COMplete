//! SM8500 instruction interpreter. Semantics, operand order, side-effect order
//! and cycle counts follow MAME's `sm85ops.h` (BSD-3-Clause, Wilbert Pol) as the
//! reference model; this is an independent Rust implementation.

use super::flags::{B, C, D, H, I, S, V, Z};
use super::{B2W, Bus, Cpu};

// ---------------------------------------------------------------------------
// Flag helpers (u32 arithmetic, exactly like MAME, so carries/borrows land
// above bit 7/15).
// ---------------------------------------------------------------------------

fn sub8(ps1: &mut u8, d1: u32, d2: u32, carry: u32, cmp: bool) -> u32 {
    let res = d1.wrapping_sub(d2).wrapping_sub(carry);
    let mut f = *ps1 & if cmp { B | I | H | D } else { B | I };
    if res > 0xFF {
        f |= C;
    }
    if res & 0xFF == 0 {
        f |= Z;
    }
    if res & 0x80 != 0 {
        f |= S;
    }
    if (d2 ^ d1) & (res ^ d1) & 0x80 != 0 {
        f |= V;
    }
    if !cmp {
        // MAME-COMPAT: SUB/SBC set D; CMP preserves D and H.
        f |= D;
        if (d1 ^ d2 ^ res) & 0x10 != 0 {
            f |= H;
        }
    }
    *ps1 = f;
    res
}

fn add8(ps1: &mut u8, d1: u32, d2: u32, carry: u32, adc: bool) -> u32 {
    let res = d1 + d2 + carry;
    let mut f = *ps1 & (B | I);
    if res > 0xFF {
        f |= C;
    }
    if res & 0xFF == 0 {
        f |= Z;
    }
    if res & 0x80 != 0 {
        f |= S;
    }
    // MAME-COMPAT: ADD uses the correct overflow formula, ADC uses the
    // subtraction formula.
    let v = if adc {
        (d2 ^ d1) & (res ^ d1)
    } else {
        (d2 ^ d1 ^ 0x80) & (res ^ d1)
    };
    if v & 0x80 != 0 {
        f |= V;
    }
    if (d1 ^ d2 ^ res) & 0x10 != 0 {
        f |= H;
    }
    *ps1 = f;
    res
}

fn logic8(ps1: &mut u8, res: u32) -> u32 {
    let mut f = *ps1 & (B | C | I | H | D);
    if res & 0xFF == 0 {
        f |= Z;
    }
    if res & 0x80 != 0 {
        f |= S;
    }
    *ps1 = f;
    res
}

fn sub16(ps1: &mut u8, d1: u32, d2: u32, carry: u32, cmp: bool) -> u32 {
    let res = d1.wrapping_sub(d2).wrapping_sub(carry);
    let mut f = *ps1 & if cmp { B | I | H | D } else { B | I };
    if res > 0xFFFF {
        f |= C;
    }
    if res & 0xFFFF == 0 {
        f |= Z;
    }
    if res & 0x8000 != 0 {
        f |= S;
    }
    if (d2 ^ d1) & (res ^ d1) & 0x8000 != 0 {
        f |= V;
    }
    if !cmp {
        f |= D;
        // MAME-COMPAT: 16-bit half carry is taken from bit 4.
        if (d1 ^ d2 ^ res) & 0x10 != 0 {
            f |= H;
        }
    }
    *ps1 = f;
    res
}

fn add16(ps1: &mut u8, d1: u32, d2: u32, carry: u32) -> u32 {
    let res = d1 + d2 + carry;
    let mut f = *ps1 & (B | I);
    if res > 0xFFFF {
        f |= C;
    }
    if res & 0xFFFF == 0 {
        f |= Z;
    }
    if res & 0x8000 != 0 {
        f |= S;
    }
    // MAME-COMPAT: ADDW/ADCW use the subtraction overflow formula.
    if (d2 ^ d1) & (res ^ d1) & 0x8000 != 0 {
        f |= V;
    }
    if (d1 ^ d2 ^ res) & 0x10 != 0 {
        f |= H;
    }
    *ps1 = f;
    res
}

fn logic16(ps1: &mut u8, res: u32) -> u32 {
    // MAME-COMPAT: ANDW/ORW/XORW leave S untouched.
    let mut f = *ps1 & (C | S | B | I | H | D);
    if res & 0xFFFF == 0 {
        f |= Z;
    }
    *ps1 = f;
    res
}

/// 8-bit ALU op by index (CMP ADD SUB ADC SBC AND OR XOR). `None` for CMP.
fn alu8(ps1: &mut u8, idx: u8, a: u8, b: u8) -> Option<u8> {
    let (d1, d2) = (a as u32, b as u32);
    let c = (*ps1 & C != 0) as u32;
    let res = match idx {
        0 => {
            sub8(ps1, d1, d2, 0, true);
            return None;
        }
        1 => add8(ps1, d1, d2, 0, false),
        2 => sub8(ps1, d1, d2, 0, false),
        3 => add8(ps1, d1, d2, c, true),
        4 => sub8(ps1, d1, d2, c, false),
        5 => logic8(ps1, d1 & d2),
        6 => logic8(ps1, d1 | d2),
        _ => logic8(ps1, d1 ^ d2),
    };
    Some(res as u8)
}

fn alu16(ps1: &mut u8, idx: u8, a: u16, b: u16) -> Option<u16> {
    let (d1, d2) = (a as u32, b as u32);
    let c = (*ps1 & C != 0) as u32;
    let res = match idx {
        0 => {
            sub16(ps1, d1, d2, 0, true);
            return None;
        }
        1 => add16(ps1, d1, d2, 0),
        2 => sub16(ps1, d1, d2, 0, false),
        3 => add16(ps1, d1, d2, c),
        4 => sub16(ps1, d1, d2, c, false),
        5 => logic16(ps1, d1 & d2),
        6 => logic16(ps1, d1 | d2),
        _ => logic16(ps1, d1 ^ d2),
    };
    Some(res as u16)
}

fn set(f: &mut u8, flag: u8, cond: bool) {
    if cond {
        *f |= flag;
    }
}

/// Unary byte ops 0..=13 (CLR NEG COM RR RL RRC RLC SRL INC DEC SRA SLL DA SWAP).
fn unary8(ps1: &mut u8, idx: u8, x: u8) -> u8 {
    let d1 = x as u32;
    let keep = D | H | B | I;
    let res: u32 = match idx {
        0 => 0,
        1 => {
            let res = (d1 as i32).wrapping_neg() as u32;
            let mut f = *ps1 & keep;
            // MAME-COMPAT: NEG sets C together with Z when the result is zero.
            set(&mut f, C | Z, res & 0xFF == 0);
            set(&mut f, S, res & 0x80 != 0);
            set(&mut f, V, res & 0xFF == 0x80);
            *ps1 = f;
            res
        }
        2 => {
            let res = !d1;
            let mut f = *ps1 & (C | keep);
            set(&mut f, Z, res & 0xFF == 0);
            set(&mut f, S, res & 0x80 != 0);
            *ps1 = f;
            res
        }
        3 | 5 => {
            let top = if idx == 3 { d1 & 1 != 0 } else { *ps1 & C != 0 };
            let res = (d1 >> 1) | if top { 0x80 } else { 0 };
            let mut f = *ps1 & keep;
            set(&mut f, C, d1 & 1 != 0);
            set(&mut f, Z, res & 0xFF == 0);
            set(&mut f, S, res & 0x80 != 0);
            set(&mut f, V, (d1 ^ res) & 0x80 != 0 && res & 0x80 == 0);
            *ps1 = f;
            res
        }
        4 | 6 => {
            let low = if idx == 4 {
                d1 & 0x80 != 0
            } else {
                *ps1 & C != 0
            };
            let res = (d1 << 1) | low as u32;
            let mut f = *ps1 & keep;
            set(&mut f, C, d1 & 0x80 != 0);
            set(&mut f, Z, res & 0xFF == 0);
            set(&mut f, S, res & 0x80 != 0);
            set(&mut f, V, (d1 ^ res) & 0x80 != 0);
            *ps1 = f;
            res
        }
        7 => {
            let res = d1 >> 1;
            let mut f = *ps1 & keep;
            set(&mut f, C, d1 & 1 != 0);
            set(&mut f, Z, res & 0xFF == 0);
            *ps1 = f;
            res
        }
        8 => {
            let res = d1 + 1;
            let mut f = *ps1 & (C | keep);
            set(&mut f, Z, res & 0xFF == 0);
            set(&mut f, S, res & 0x80 != 0);
            // MAME-COMPAT: V is set on $FF -> $00 rather than $7F -> $80.
            set(&mut f, V, (d1 ^ res) & 0x80 != 0 && res & 0x80 == 0);
            *ps1 = f;
            res
        }
        9 => {
            let res = d1.wrapping_sub(1);
            let mut f = *ps1 & (C | keep);
            set(&mut f, Z, res & 0xFF == 0);
            set(&mut f, S, res & 0x80 != 0);
            // MAME-COMPAT: V is set on $00 -> $FF rather than $80 -> $7F.
            set(&mut f, V, (d1 ^ res) & 0x80 != 0 && res & 0x80 != 0);
            *ps1 = f;
            res
        }
        10 => {
            let res = (d1 >> 1) | (d1 & 0x80);
            let mut f = *ps1 & keep;
            set(&mut f, C, d1 & 1 != 0);
            set(&mut f, Z, res & 0xFF == 0);
            set(&mut f, S, res & 0x80 != 0);
            *ps1 = f;
            res
        }
        11 => {
            let res = d1 << 1;
            let mut f = *ps1 & keep;
            set(&mut f, C, d1 & 0x80 != 0);
            set(&mut f, Z, res & 0xFF == 0);
            set(&mut f, S, res & 0x80 != 0);
            *ps1 = f;
            res
        }
        12 => da8(ps1, d1),
        _ => (d1 << 4) | (d1 >> 4),
    };
    res as u8
}

/// Decimal adjust, following MAME's SM8500 core (BSD-3-Clause, copyright
/// Wilbert Pol; notice in THIRD-PARTY-NOTICES.md at the repository root).
fn da8(ps1: &mut u8, d1: u32) -> u32 {
    let mut res = d1;
    let f = *ps1;
    let mut f_out = f;
    if f & D != 0 {
        if f & C != 0 {
            res += if f & H != 0 { 0x9A } else { 0xA0 };
        } else if f & H != 0 {
            res += 0xFA;
        }
    } else if f & C != 0 {
        if f & H != 0 || res & 0x0F >= 10 {
            res += 0x66;
        } else {
            res += 0x60;
        }
    } else if f & H != 0 {
        if res & 0xF0 < 0xA0 {
            res += 0x06;
        } else {
            res += 0x66;
            f_out |= C;
        }
    } else if res & 0x0F < 10 {
        if res & 0xF0 >= 0xA0 {
            res += 0x60;
            f_out |= C;
        }
    } else if res & 0xF0 < 0x90 {
        res += 0x06;
    } else {
        res += 0x66;
        f_out |= C;
    }
    f_out &= !(Z | S);
    set(&mut f_out, Z, res & 0xFF == 0);
    set(&mut f_out, S, res & 0x80 != 0);
    *ps1 = f_out;
    res
}

fn inc16(ps1: &mut u8, d1: u32) -> u32 {
    let res = d1 + 1;
    let mut f = *ps1 & (C | D | H | B | I);
    set(&mut f, Z, res & 0xFFFF == 0);
    set(&mut f, S, res & 0x8000 != 0);
    set(&mut f, V, (d1 ^ res) & 0x8000 != 0 && res & 0x8000 == 0);
    *ps1 = f;
    res
}

fn dec16(ps1: &mut u8, d1: u32) -> u32 {
    let res = d1.wrapping_sub(1);
    let mut f = *ps1 & (C | D | H | B | I);
    set(&mut f, Z, res & 0xFFFF == 0);
    set(&mut f, S, res & 0x8000 != 0);
    set(&mut f, V, (d1 ^ res) & 0x8000 != 0 && res & 0x8000 != 0);
    *ps1 = f;
    res
}

pub(super) fn condition(ps1: u8, cc: u8) -> bool {
    let s = ps1 & S != 0;
    let v = ps1 & V != 0;
    let z = ps1 & Z != 0;
    let c = ps1 & C != 0;
    match cc & 0x0F {
        0x0 => false,
        0x1 => s != v,
        0x2 => z || (s != v),
        0x3 => z || c,
        0x4 => v,
        0x5 => s,
        0x6 => z,
        0x7 => c,
        0x8 => true,
        0x9 => s == v,
        0xA => !z && (s == v),
        0xB => !(z || c),
        0xC => !v,
        0xD => !s,
        0xE => !z,
        _ => !c,
    }
}

const fn rel(pc: u16, d: u8) -> u16 {
    pc.wrapping_add(d as i8 as i16 as u16)
}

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
