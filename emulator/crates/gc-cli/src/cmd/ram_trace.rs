//! `ram-trace`: record RAM at each display-page flip (or each vblank).

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use gc_core::{System, regs};

use crate::args::{AnyResult, Press, StateArgs, Tap, parse_press, parse_ram_addresses, parse_tap};
use crate::harness::{apply_input, finish_state, start_system_with_carts};

#[derive(clap::Args)]
pub struct RamTraceArgs {
    #[arg(long)]
    pub cart: Option<PathBuf>,
    #[arg(long)]
    pub cart2: Option<PathBuf>,
    /// Maximum number of vblanks to run, counted from the start or loaded state.
    #[arg(long, default_value_t = 3_600)]
    pub frames: u64,
    /// RAM addresses/ranges in hex: on-chip 0000-03FF or extended E000-FFFF,
    /// e.g. E1-EF,FC-FF.
    #[arg(long, default_value = "E1-EF,FC-FF")]
    pub addresses: String,
    /// Record a row at every vblank instead of at each display-page flip,
    /// for games that draw to one page.
    #[arg(long)]
    pub vblank: bool,
    /// Write the CSV trace to this file.
    #[arg(long, short)]
    pub out: PathBuf,
    /// Scripted input, as for `run`.
    #[arg(long, value_parser = parse_press)]
    pub press: Vec<Press>,
    /// Scripted stylus taps, as for `run`.
    #[arg(long, value_parser = parse_tap)]
    pub tap: Vec<Tap>,
    #[command(flatten)]
    pub state: StateArgs,
}

pub fn run(roms: &Option<PathBuf>, args: RamTraceArgs) -> AnyResult<()> {
    let RamTraceArgs {
        cart,
        cart2,
        frames,
        addresses,
        vblank,
        out,
        press,
        tap,
        state,
    } = args;
    if frames == 0 {
        return Err("--frames must be greater than zero".into());
    }
    let addresses = parse_ram_addresses(&addresses)?;
    let (mut sys, start) = start_system_with_carts(roms, [cart, cart2], &state)?;
    let mut writer = BufWriter::new(File::create(&out)?);
    write_ram_trace_header(&mut writer, &addresses)?;
    let mut old_page = sys.bus().reg(regs::LCDC) & 0x40;
    let mut old_frame = sys.frame();
    let mut loops = 0u64;
    while sys.frame() - start < frames {
        apply_input(&mut sys, start, &press, &tap);
        sys.step();
        let page = sys.bus().reg(regs::LCDC) & 0x40;
        let due = if vblank { sys.frame() != old_frame } else { page != old_page };
        if due {
            loops += 1;
            write_ram_trace_row(&mut writer, loops, &sys, &addresses)?;
        }
        old_page = page;
        old_frame = sys.frame();
    }
    writer.flush()?;
    println!(
        "recorded {loops} {} over {} vblanks to {}",
        if vblank { "rows" } else { "page flips" },
        sys.frame() - start,
        out.display()
    );
    finish_state(&sys, &state)?;
    Ok(())
}

fn write_ram_trace_header(writer: &mut dyn Write, addresses: &[u16]) -> io::Result<()> {
    write!(writer, "loop,frame,cycles,pc")?;
    for address in addresses {
        write!(writer, ",ram_{address:02X}")?;
    }
    writeln!(writer)
}

fn write_ram_trace_row(
    writer: &mut dyn Write,
    loop_number: u64,
    sys: &System,
    addresses: &[u16],
) -> io::Result<()> {
    write!(
        writer,
        "{loop_number},{},{},{:04X}",
        sys.frame(),
        sys.cycles(),
        sys.cpu().pc
    )?;
    for &address in addresses {
        let value = match address.checked_sub(0xE000) {
            Some(offset) => sys.ext_ram()[usize::from(offset)],
            None => sys.bus().ram()[usize::from(address)],
        };
        write!(writer, ",{value:02X}")?;
    }
    writeln!(writer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::test_system;

    #[test]
    fn ram_trace_writes_csv_header_and_values() {
        let mut system = test_system();
        system.bus_mut().ram_mut()[0xE1] = 0xA5;
        system.bus_mut().ext_ram_mut()[2] = 0x5A;
        let addresses = [0xE1, 0xE002];
        let mut csv = Vec::new();
        write_ram_trace_header(&mut csv, &addresses).unwrap();
        write_ram_trace_row(&mut csv, 1, &system, &addresses).unwrap();
        assert_eq!(
            String::from_utf8(csv).unwrap(),
            format!(
                "loop,frame,cycles,pc,ram_E1,ram_E002\n1,0,0,{:04X},A5,5A\n",
                system.cpu().pc
            )
        );
    }
}
