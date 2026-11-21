//! Instruction length decoding and control-flow classification, shared by the
//! interpreter tests, the disassembler, the debugger and (later) the recompiler.

pub const MAX_INSTR_LEN: usize = 4;

/// Control-flow effect of an instruction, for tracing and code-flow analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// Falls through to the next instruction.
    Next,
    /// Unconditional jump to a known address.
    Jump(u16),
    /// Conditional branch: either the target or fall-through.
    Branch(u16),
    /// Call to a known address.
    Call(u16),
    /// Jump through a register or memory (target unknown statically).
    JumpIndirect,
    /// Call through a register or memory.
    CallIndirect,
    Return,
    ReturnInterrupt,
    Halt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instr {
    pub addr: u16,
    pub len: u8,
    /// Raw bytes; only `len` are meaningful.
    pub bytes: [u8; MAX_INSTR_LEN],
}

impl Instr {
    pub fn opcode(&self) -> u8 {
        self.bytes[0]
    }

    pub fn raw(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }

    pub fn next_addr(&self) -> u16 {
        self.addr.wrapping_add(self.len as u16)
    }

    fn rel(&self, byte: usize) -> u16 {
        self.next_addr()
            .wrapping_add(self.bytes[byte] as i8 as i16 as u16)
    }

    fn imm16(&self, at: usize) -> u16 {
        u16::from_be_bytes([self.bytes[at], self.bytes[at + 1]])
    }

    pub fn flow(&self) -> Flow {
        let op = self.opcode();
        match op {
            0x2A | 0x2B => Flow::Branch(self.rel(3)),
            0x3E => Flow::JumpIndirect,
            0x3F => Flow::CallIndirect,
            0x49 => Flow::Call(self.imm16(1)),
            0x70..=0x77 => Flow::Branch(self.rel(1)),
            0x80..=0x8F => Flow::Branch(self.rel(2)),
            0x98 => Flow::Jump(self.imm16(1)),
            0x90 => Flow::Next,
            0x91..=0x9F => Flow::Branch(self.imm16(1)),
            0xD8 => Flow::Jump(self.rel(1)),
            0xD0 => Flow::Next,
            0xD1..=0xDF => Flow::Branch(self.rel(1)),
            0xE0..=0xEF => Flow::Call(0x1000 | ((op as u16 & 0x0F) << 8) | self.bytes[1] as u16),
            0xF1 => Flow::Halt,
            0xF8 => Flow::Return,
            0xF9 => Flow::ReturnInterrupt,
            _ => Flow::Next,
        }
    }
}

/// Instruction length given the opcode and the byte following it.
pub fn instr_len(op: u8, b1: u8) -> u8 {
    let mode = b1 & 0xC0;
    match op {
        0x00..=0x1B => 2,
        0x1C | 0x1D => 3,
        0x1E | 0x1F => 2,
        0x20..=0x29 => 2 + (mode == 0x80) as u8,
        0x2A | 0x2B => 4,
        0x2C => 2,
        // MAME-COMPAT: MAME executes 2D/3D as 1-byte instructions.
        0x2D => 1,
        0x2E => 2,
        0x2F => 3,
        0x30..=0x3B => 2 + 2 * (mode == 0x80) as u8,
        0x3C => 2,
        0x3D => 1,
        0x3E | 0x3F => 2 + 2 * (mode == 0x40) as u8,
        0x40..=0x4A => 3,
        0x4B => 4,
        0x4C..=0x58 => 3,
        0x59 => 1,
        0x5A | 0x5B => 3 + (mode == 0x80) as u8,
        0x5C | 0x5D => 3,
        0x5E | 0x5F => 4,
        0x60..=0x67 => 3,
        0x68..=0x6F => 4,
        0x70..=0x77 => 2,
        0x78..=0x7F => 3,
        0x80..=0x9F => 3,
        0xA0..=0xEF => 2,
        0xF0..=0xFF => 1,
    }
}

/// Decodes one instruction using `fetch` to read bytes.
pub fn decode(addr: u16, mut fetch: impl FnMut(u16) -> u8) -> Instr {
    let mut bytes = [0u8; MAX_INSTR_LEN];
    bytes[0] = fetch(addr);
    bytes[1] = fetch(addr.wrapping_add(1));
    let len = instr_len(bytes[0], bytes[1]);
    for (i, b) in bytes.iter_mut().enumerate().take(len as usize).skip(2) {
        *b = fetch(addr.wrapping_add(i as u16));
    }
    if len == 1 {
        bytes[1] = 0;
    }
    Instr { addr, len, bytes }
}
