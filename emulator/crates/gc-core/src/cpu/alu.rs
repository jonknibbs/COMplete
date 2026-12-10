//! The SM8500's arithmetic and flag rules, as the interpreter applies them:
//! u32 arithmetic exactly like MAME's `sm85ops.h`, so carries and borrows
//! land above bit 7/15.

use super::flags::{B, C, D, H, I, S, V, Z};

// ---------------------------------------------------------------------------
// Flag helpers (u32 arithmetic, exactly like MAME, so carries/borrows land
// above bit 7/15).
// ---------------------------------------------------------------------------

pub(super) fn sub8(ps1: &mut u8, d1: u32, d2: u32, carry: u32, cmp: bool) -> u32 {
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

pub(super) fn add8(ps1: &mut u8, d1: u32, d2: u32, carry: u32, adc: bool) -> u32 {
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

pub(super) fn logic8(ps1: &mut u8, res: u32) -> u32 {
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

pub(super) fn sub16(ps1: &mut u8, d1: u32, d2: u32, carry: u32, cmp: bool) -> u32 {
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

pub(super) fn add16(ps1: &mut u8, d1: u32, d2: u32, carry: u32) -> u32 {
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

pub(super) fn logic16(ps1: &mut u8, res: u32) -> u32 {
    // MAME-COMPAT: ANDW/ORW/XORW leave S untouched.
    let mut f = *ps1 & (C | S | B | I | H | D);
    if res & 0xFFFF == 0 {
        f |= Z;
    }
    *ps1 = f;
    res
}

/// 8-bit ALU op by index (CMP ADD SUB ADC SBC AND OR XOR). `None` for CMP.
pub(super) fn alu8(ps1: &mut u8, idx: u8, a: u8, b: u8) -> Option<u8> {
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

pub(super) fn alu16(ps1: &mut u8, idx: u8, a: u16, b: u16) -> Option<u16> {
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

pub(super) fn set(f: &mut u8, flag: u8, cond: bool) {
    if cond {
        *f |= flag;
    }
}

/// Unary byte ops 0..=13 (CLR NEG COM RR RL RRC RLC SRL INC DEC SRA SLL DA SWAP).
pub(super) fn unary8(ps1: &mut u8, idx: u8, x: u8) -> u8 {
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
pub(super) fn da8(ps1: &mut u8, d1: u32) -> u32 {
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

pub(super) fn inc16(ps1: &mut u8, d1: u32) -> u32 {
    let res = d1 + 1;
    let mut f = *ps1 & (C | D | H | B | I);
    set(&mut f, Z, res & 0xFFFF == 0);
    set(&mut f, S, res & 0x8000 != 0);
    set(&mut f, V, (d1 ^ res) & 0x8000 != 0 && res & 0x8000 == 0);
    *ps1 = f;
    res
}

pub(super) fn dec16(ps1: &mut u8, d1: u32) -> u32 {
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

pub(super) const fn rel(pc: u16, d: u8) -> u16 {
    pc.wrapping_add(d as i8 as i16 as u16)
}
