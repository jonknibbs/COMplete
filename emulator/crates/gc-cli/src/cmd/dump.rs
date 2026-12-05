//! `dump`: read a memory region after a run or state restore.

use std::path::PathBuf;

use gc_core::{StopReason, System};

use crate::args::{AnyResult, StateArgs, parse_hex};
use crate::harness::{finish_state, start_system_with_carts};

#[derive(clap::Args)]
pub struct DumpArgs {
    #[arg(long, value_enum)]
    pub region: DumpRegion,
    #[arg(long)]
    pub cart: Option<PathBuf>,
    #[arg(long)]
    pub cart2: Option<PathBuf>,
    /// Byte offset/address in hexadecimal.
    #[arg(long, default_value = "0", value_parser = parse_hex)]
    pub offset: u32,
    /// Number of bytes to dump (maximum 1 MiB).
    #[arg(long, default_value_t = 256)]
    pub count: usize,
    /// Run this many frames before reading memory.
    #[arg(long, default_value_t = 0)]
    pub frames: u64,
    /// Write raw bytes to this file; otherwise print a hex listing.
    #[arg(long, short)]
    pub out: Option<PathBuf>,
    #[command(flatten)]
    pub state: StateArgs,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DumpRegion {
    Cpu,
    Ram,
    Vram,
    Ext,
    Internal,
    Kernel,
    Cart1,
    Cart2,
}

pub fn run(roms: &Option<PathBuf>, args: DumpArgs) -> AnyResult<()> {
    let DumpArgs {
        region,
        cart,
        cart2,
        offset,
        count,
        frames,
        out,
        state,
    } = args;
    if count == 0 || count > 0x10_0000 {
        return Err("dump count must be between 1 and 1048576 bytes".into());
    }
    let (mut sys, start) = start_system_with_carts(roms, [cart, cart2], &state)?;
    while sys.frame() - start < frames {
        let reason = sys.run_frame();
        if reason != StopReason::Done {
            return Err(format!("execution stopped before dump: {reason:?}").into());
        }
    }
    let bytes = dump_memory(&sys, region, offset as usize, count)?;
    if let Some(path) = out {
        std::fs::write(&path, &bytes).map_err(|error| format!("{}: {error}", path.display()))?;
        println!("wrote {} bytes to {}", bytes.len(), path.display());
    } else {
        for (line, chunk) in bytes.chunks(16).enumerate() {
            let address = offset as usize + line * 16;
            let hex = chunk
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<Vec<_>>()
                .join(" ");
            println!("{address:06X}: {hex}");
        }
    }
    finish_state(&sys, &state)?;
    Ok(())
}

fn dump_memory(
    sys: &System,
    region: DumpRegion,
    offset: usize,
    count: usize,
) -> AnyResult<Vec<u8>> {
    let length = match region {
        DumpRegion::Cpu => 0x1_0000,
        DumpRegion::Ram => sys.bus().ram().len(),
        DumpRegion::Vram => sys.bus().vram().len(),
        DumpRegion::Ext => sys.bus().ext_ram().len(),
        DumpRegion::Internal => sys.bus().bios().internal.len(),
        DumpRegion::Kernel => sys.bus().bios().kernel.len(),
        DumpRegion::Cart1 => sys.bus().carts()[0].as_ref().map_or(0, |cart| cart.rom.len()),
        DumpRegion::Cart2 => sys.bus().carts()[1].as_ref().map_or(0, |cart| cart.rom.len()),
    };
    let end = offset
        .checked_add(count)
        .filter(|&end| end <= length)
        .ok_or_else(|| {
            format!(
                "dump range 0x{offset:X}..0x{:X} exceeds region size 0x{length:X}",
                offset.saturating_add(count)
            )
        })?;

    let bytes = match region {
        DumpRegion::Cpu => (offset..end)
            .map(|address| sys.peek(address as u16))
            .collect(),
        DumpRegion::Ram => sys.bus().ram()[offset..end].to_vec(),
        DumpRegion::Vram => sys.bus().vram()[offset..end].to_vec(),
        DumpRegion::Ext => sys.bus().ext_ram()[offset..end].to_vec(),
        DumpRegion::Internal => sys.bus().bios().internal[offset..end].to_vec(),
        DumpRegion::Kernel => sys.bus().bios().kernel[offset..end].to_vec(),
        DumpRegion::Cart1 | DumpRegion::Cart2 => {
            let slot = usize::from(region == DumpRegion::Cart2);
            let cart = sys.bus().carts()[slot]
                .as_ref()
                .ok_or_else(|| format!("cartridge slot {} is empty", slot + 1))?;
            cart.rom[offset..end].to_vec()
        }
    };
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::test_system;

    #[test]
    fn dump_reads_cpu_and_physical_regions() {
        let system = test_system();
        assert_eq!(
            dump_memory(&system, DumpRegion::Cpu, 0x30, 1).unwrap(),
            [0xA5]
        );
        assert_eq!(
            dump_memory(&system, DumpRegion::Vram, 0, 1).unwrap(),
            [0x5A]
        );
        assert_eq!(dump_memory(&system, DumpRegion::Ext, 0, 1).unwrap(), [0xC3]);
        assert_eq!(
            dump_memory(&system, DumpRegion::Cart2, 0, 1).unwrap(),
            [0xA6]
        );
        assert!(dump_memory(&system, DumpRegion::Ram, 0x3FF, 2).is_err());
        assert!(dump_memory(&system, DumpRegion::Cart1, 0, 1).is_err());
    }
}
