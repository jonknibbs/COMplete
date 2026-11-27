//! `disasm`: linear disassembly of BIOS or cartridge bytes.

use std::path::{Path, PathBuf};

use gc_core::Cart;
use gc_core::cpu::{decode, format_instr};

use crate::args::{AnyResult, parse_hex};
use crate::harness::load_bios;

#[derive(clap::Args)]
pub struct DisasmArgs {
    /// `internal`, `kernel`, or a cartridge path.
    pub source: String,
    /// Byte offset into the source (hex).
    #[arg(long, default_value = "0", value_parser = parse_hex)]
    pub offset: u32,
    /// CPU address to display for the first byte (hex). Defaults to the
    /// address the bytes would have in the matching window.
    #[arg(long, value_parser = parse_hex)]
    pub base: Option<u32>,
    #[arg(long, default_value_t = 64)]
    pub count: usize,
}

pub fn run(roms: &Option<PathBuf>, args: DisasmArgs) -> AnyResult<()> {
    let DisasmArgs {
        source,
        offset,
        base,
        count,
    } = args;
    let (data, default_base): (Vec<u8>, u32) = match source.as_str() {
        "internal" => (load_bios(roms)?.internal.to_vec(), 0x1000 + offset),
        "kernel" => (load_bios(roms)?.kernel.to_vec(), 0x2000 | (offset & 0x1FFF)),
        path => (
            Cart::load(Path::new(path))?.rom.to_vec(),
            0x2000 | (offset & 0x1FFF),
        ),
    };
    let base = base.unwrap_or(default_base) as u16;
    let start = offset as usize;
    if start >= data.len() {
        return Err(format!("offset 0x{offset:X} is past the end (0x{:X})", data.len()).into());
    }
    let mut addr = base;
    let mut pos = start;
    for _ in 0..count {
        if pos >= data.len() {
            break;
        }
        let instr = decode(addr, |a| {
            data.get(pos + a.wrapping_sub(addr) as usize)
                .copied()
                .unwrap_or(0)
        });
        println!("{}", format_instr(&instr));
        pos += instr.len as usize;
        addr = addr.wrapping_add(instr.len as u16);
    }
    Ok(())
}
