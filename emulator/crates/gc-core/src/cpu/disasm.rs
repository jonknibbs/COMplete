//! SM8500 disassembler.
//!
//! Syntax (project-specific, not MAME's):
//! * `r0`-`r15` / `rr0`-`rr14`: banked registers; named on-chip registers by name.
//! * `$xx` / `$xxxx`: a memory address (zero page addresses are registers).
//! * `#$xx`: immediate. `@r`, `(r)+`, `-(r)`, `$d(r)`: indirect addressing.

use super::B2W;
use super::decode::Instr;
use crate::regs;

const UNARY: [&str; 16] = [
    "clr", "neg", "com", "rr", "rl", "rrc", "rlc", "srl", "inc", "dec", "sra", "sll", "da", "swap",
    "push", "pop",
];
const ALU: [&str; 8] = ["cmp", "add", "sub", "adc", "sbc", "and", "or", "xor"];
const COND: [&str; 16] = [
    "f", "lt", "le", "ule", "ov", "mi", "z", "c", "", "ge", "gt", "ugt", "nov", "pl", "nz", "nc",
];

/// Byte register / zero-page operand.
fn r8(a: u16) -> String {
    if a < 0x10 {
        format!("r{a}")
    } else if let Some(n) = regs::name(a) {
        n.to_owned()
    } else {
        format!("${a:02X}")
    }
}

/// Word register operand.
fn r16(a: u16) -> String {
    if a < 0x10 && a & 1 == 0 {
        format!("rr{a}")
    } else if a == regs::SPH {
        "SP".to_owned()
    } else {
        r8(a)
    }
}

fn cc(op: u8) -> &'static str {
    COND[(op & 0x0F) as usize]
}

/// Byte-pointer addressing (`ARG_rmb`), returns (register, operand text).
fn ea_byte(b: u8, disp: u8) -> (u8, String) {
    let reg = (b >> 3) & 7;
    let p = b & 7;
    let ea = match b & 0xC0 {
        0x00 => format!("@r{p}"),
        0x40 => format!("(r{p})+"),
        0x80 if p == 0 => r8(disp as u16),
        0x80 => format!("${disp:02X}(r{p})"),
        _ => format!("-(r{p})"),
    };
    (reg, ea)
}

/// Word-pointer addressing (`ARG_rmw`/`ARG_smw`), returns (register field, operand text).
fn ea_word(b: u8, disp: u16) -> (u8, String) {
    let reg = (b >> 3) & 7;
    let p = B2W[(b & 7) as usize];
    let ea = match b & 0xC0 {
        0x00 => format!("@rr{p}"),
        0x40 => format!("(rr{p})+"),
        0x80 if b & 7 == 0 => format!("${disp:04X}"),
        0x80 => format!("${disp:04X}(rr{p})"),
        _ => format!("-(rr{p})"),
    };
    (reg, ea)
}

/// Bit address used by 1C/1D/2A/2B: `$FFdd` or `$dd(rN)`.
fn bit_addr(b: u8, d: u8) -> String {
    if b & 0x38 != 0 {
        format!("${d:02X}(r{})", (b >> 3) & 7)
    } else {
        format!("$FF{d:02X}")
    }
}

fn target(i: &Instr) -> String {
    match i.flow() {
        super::Flow::Jump(t) | super::Flow::Branch(t) | super::Flow::Call(t) => format!("${t:04X}"),
        _ => String::from("?"),
    }
}

/// Returns the disassembly text (mnemonic and operands) for an instruction.
#[expect(
    clippy::too_many_lines,
    reason = "the mnemonic table: one arm per opcode group, in opcode order"
)]
pub fn disasm(i: &Instr) -> String {
    let op = i.opcode();
    let [_, b1, b2, b3] = i.bytes;
    let w12 = u16::from_be_bytes([b1, b2]);
    let w23 = u16::from_be_bytes([b2, b3]);
    let alu = ALU[(op & 7) as usize];
    match op {
        0x00..=0x0F => format!("{} {}", UNARY[op as usize], r8(b1 as u16)),
        0x10..=0x17 => {
            if b1 & 0xC0 == 0 {
                format!("{alu} r{}, r{}", (b1 >> 3) & 7, b1 & 7)
            } else {
                // MAME-COMPAT: non-zero mode bits make the whole byte the destination.
                format!("{alu} {}, r0", r8(b1 as u16))
            }
        }
        0x18 => format!("incw {}", r16(b1 as u16)),
        0x19 => format!("decw {}", r16(b1 as u16)),
        0x1A | 0x1B => {
            let base = if op == 0x1A { 0 } else { 8 };
            if b1 & 0xC0 == 0 {
                format!("{} @r{}", UNARY[base + (b1 & 7) as usize], (b1 >> 3) & 7)
            } else {
                format!("{} @{}", UNARY[base], r8(b1 as u16))
            }
        }
        0x1C => format!("bclr {}, #{}", bit_addr(b1, b2), b1 & 7),
        0x1D => format!("bset {}, #{}", bit_addr(b1, b2), b1 & 7),
        0x1E => format!("pushw {}", r16(b1 as u16)),
        0x1F => format!("popw {}", r16(b1 as u16)),
        0x20..=0x27 => {
            let (reg, ea) = ea_byte(b1, b2);
            format!("{alu} r{reg}, {ea}")
        }
        0x28 => {
            let (reg, ea) = ea_byte(b1, b2);
            format!("mov r{reg}, {ea}")
        }
        0x29 => {
            let (reg, ea) = ea_byte(b1, b2);
            format!("mov {ea}, r{reg}")
        }
        0x2A | 0x2B => format!(
            "{} {}, #{}, {}",
            if op == 0x2A { "bbc" } else { "bbs" },
            bit_addr(b1, b2),
            b1 & 7,
            target(i)
        ),
        0x2C => format!("exts {}", r16(b1 as u16)),
        0x2D | 0x3D | 0x59 | 0xF2..=0xF7 => format!("db ${op:02X}  ; unknown opcode"),
        0x2E => format!("mov PS0, #${b1:02X}"),
        0x2F => format!("btst {}, #${b2:02X}", r8(b1 as u16)),
        0x30..=0x37 => {
            let (reg, ea) = ea_word(b1, w23);
            format!("{alu} r{reg}, {ea}")
        }
        0x38 => {
            let (reg, ea) = ea_word(b1, w23);
            format!("mov r{reg}, {ea}")
        }
        0x39 => {
            let (reg, ea) = ea_word(b1, w23);
            format!("mov {ea}, r{reg}")
        }
        0x3A => {
            let (reg, ea) = ea_word(b1, w23);
            format!("movw rr{}, {ea}", B2W[reg as usize])
        }
        0x3B => {
            let (reg, ea) = ea_word(b1, w23);
            format!("movw {ea}, rr{}", B2W[reg as usize])
        }
        0x3C => {
            if b1 & 0xC0 == 0 {
                format!(
                    "movw rr{}, rr{}",
                    B2W[((b1 >> 3) & 7) as usize],
                    B2W[(b1 & 7) as usize]
                )
            } else {
                format!("movw {}, rr0", r16(b1 as u16))
            }
        }
        0x3E | 0x3F => {
            let m = if op == 0x3E { "jmp" } else { "call" };
            match b1 & 0xC0 {
                0x00 => format!("{m} rr{}", B2W[(b1 & 7) as usize]),
                0x40 if b1 & 0x38 != 0 => format!("{m} @${w23:04X}(r{})", (b1 >> 3) & 7),
                0x40 => format!("{m} @${w23:04X}"),
                _ => format!("{m} ?  ; invalid mode, MAME jumps to $0000"),
            }
        }
        0x40..=0x47 => format!("{alu} {}, {}", r8(b2 as u16), r8(b1 as u16)),
        0x48 => format!("mov {}, {}", r8(b2 as u16), r8(b1 as u16)),
        0x49 => format!("call ${w12:04X}"),
        0x4A => format!("movw {}, {}", r16(b2 as u16), r16(b1 as u16)),
        0x4B => format!("movw {}, #${w23:04X}", r16(b1 as u16)),
        0x4C => format!("mult {}, {}", r16(b2 as u16), r8(b1 as u16)),
        0x4D => format!("mult {}, #${b1:02X}", r16(b2 as u16)),
        0x4E => match b1 & 0xC0 {
            0x00 => format!("bmov BF, {}, #{}", r8(b2 as u16), b1 & 7),
            0x40 => format!("bmov {}, #{}, BF", r8(b2 as u16), b1 & 7),
            _ => format!("bmov ?  ; mode ${b1:02X} is a no-op"),
        },
        0x4F => {
            const N: [&str; 4] = ["bcmp", "band", "bor", "bxor"];
            format!(
                "{} BF, {}, #{}",
                N[(b1 >> 6) as usize],
                r8(b2 as u16),
                b1 & 7
            )
        }
        0x50..=0x57 => format!("{alu} {}, #${b1:02X}", r8(b2 as u16)),
        0x58 => format!("mov {}, #${b1:02X}", r8(b2 as u16)),
        0x5A | 0x5B => {
            let m = if op == 0x5A { "cmp" } else { "mov" };
            let p = b1 & 7;
            match b1 & 0xC0 {
                0x00 => format!("{m} @r{p}, #${b2:02X}"),
                0x40 => format!("{m} (r{p})+, #${b2:02X}"),
                0x80 => format!("{m} ${b2:02X}(r{p}), #${b3:02X}"),
                _ => format!("{m} -(r{p}), #${b2:02X}"),
            }
        }
        0x5C => format!("div {}, {}", r16(b2 as u16), r16(b1 as u16)),
        0x5D => format!("div {}, #${b1:02X}", r16(b2 as u16)),
        0x5E => format!("movm {}, #${b2:02X}, {}", r8(b1 as u16), r8(b3 as u16)),
        0x5F => format!("movm {}, #${b2:02X}, #${b3:02X}", r8(b1 as u16)),
        0x60..=0x67 => format!("{alu}w {}, {}", r16(b2 as u16), r16(b1 as u16)),
        0x68..=0x6F => format!("{alu}w {}, #${w23:04X}", r16(b1 as u16)),
        0x70..=0x77 => format!("dbnz r{}, {}", op & 7, target(i)),
        0x78..=0x7F => format!("movw rr{}, #${w12:04X}", B2W[(op & 7) as usize]),
        0x80..=0x87 => format!("bbc {}, #{}, {}", r8(b1 as u16), op & 7, target(i)),
        0x88..=0x8F => format!("bbs {}, #{}, {}", r8(b1 as u16), op & 7, target(i)),
        0x90..=0x9F => {
            let c = cc(op);
            if c.is_empty() {
                format!("jmp ${w12:04X}")
            } else {
                format!("jmp {c}, ${w12:04X}")
            }
        }
        0xA0..=0xA7 => format!("bclr {}, #{}", r8(b1 as u16), op & 7),
        0xA8..=0xAF => format!("bset {}, #{}", r8(b1 as u16), op & 7),
        0xB0..=0xB7 => format!("mov r{}, {}", op & 7, r8(b1 as u16)),
        0xB8..=0xBF => format!("mov {}, r{}", r8(b1 as u16), op & 7),
        0xC0..=0xC7 => format!("mov r{}, #${b1:02X}", op & 7),
        0xC8..=0xCF => format!("mov {}, #${b1:02X}", r8(0x10 + (op & 7) as u16)),
        0xD0..=0xDF => {
            let c = cc(op);
            let t = target(i);
            if c.is_empty() {
                format!("br {t}")
            } else if op == 0xD0 {
                // Never taken; show the encoded target anyway.
                let tt = i.next_addr().wrapping_add(b1 as i8 as i16 as u16);
                format!("br f, ${tt:04X}")
            } else {
                format!("br {c}, {t}")
            }
        }
        0xE0..=0xEF => format!("cals {}", target(i)),
        0xF0 => "stop".into(),
        0xF1 => "halt".into(),
        0xF8 => "ret".into(),
        0xF9 => "iret".into(),
        0xFA => "clrc".into(),
        0xFB => "comc".into(),
        0xFC => "setc".into(),
        0xFD => "ei".into(),
        0xFE => "di".into(),
        0xFF => "nop".into(),
    }
}

/// Full listing line: `AAAA: BB BB BB BB  mnemonic operands`.
pub fn format_instr(i: &Instr) -> String {
    let mut hex = String::new();
    for k in 0..4 {
        if k < i.len as usize {
            hex.push_str(&format!("{:02X} ", i.bytes[k]));
        } else {
            hex.push_str("   ");
        }
    }
    format!("{:04X}: {hex} {}", i.addr, disasm(i))
}
