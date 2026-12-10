//! Profile selected cartridge routines from a save state: calls, inclusive
//! machine cycles, DMA blits, and the RAM each one writes at main level
//! (interrupt handlers excluded). Used to sort a game's frame into logic and
//! drawing passes before writing a high-refresh enhancement.
//!
//! ```text
//! cargo run --release -q -p gc-enhance --example routine_profile -- \
//!     ROM_DIR CART STATE FRAMES OVERCLOCK_PERCENT DMA(0|1) BUTTONS BANK:PC[,BANK:PC...]
//! ```
//!
//! `BUTTONS` is `idle`, or `+`-joined names (`right+b`). Patch ids may follow
//! the entries as further arguments.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::Path;

use gc_core::cpu::Bus;
use gc_core::bus::{Bank, BankSource};
use gc_core::{Bios, Cart, System, button, regs};

struct Active {
    entry: usize,
    sp: u16,
    cycles: u64,
    blits: u64,
}

#[derive(Default)]
struct Stats {
    calls: u64,
    cycles: u64,
    blits: u64,
    writes: BTreeSet<u16>,
}

fn mapped(system: &System, pc: u16, bank: u8) -> bool {
    if !(0x2000..0xA000).contains(&pc) {
        return false;
    }
    let window = usize::from((pc - 0x2000) >> 13);
    system.bus().banks()[window]
        == (Bank {
            source: BankSource::Cart(0),
            offset: u32::from(bank) << 13,
        })
}

fn ranges(addresses: &BTreeSet<u16>) -> String {
    let mut out = Vec::new();
    let mut iter = addresses.iter().copied().peekable();
    while let Some(start) = iter.next() {
        let mut end = start;
        while iter.peek() == Some(&end.wrapping_add(1)) {
            end = iter.next().unwrap_or(end);
        }
        out.push(if start == end {
            format!("{start:04X}")
        } else {
            format!("{start:04X}-{end:04X}")
        });
    }
    out.join(",")
}

fn parse_buttons(text: &str) -> Result<u16, Box<dyn Error>> {
    if text == "idle" {
        return Ok(0);
    }
    let mut buttons = 0;
    for name in text.split('+') {
        buttons |= match name {
            "up" => button::UP,
            "down" => button::DOWN,
            "left" => button::LEFT,
            "right" => button::RIGHT,
            "a" => button::A,
            "b" => button::B,
            "c" => button::C,
            "d" => button::D,
            _ => return Err(format!("unknown button {name}").into()),
        };
    }
    Ok(buttons)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() < 9 {
        return Err("usage: routine_profile ROM_DIR CART STATE FRAMES OVERCLOCK_PERCENT DMA(0|1) BUTTONS BANK:PC[,BANK:PC...] [PATCH_ID...]".into());
    }
    let frames: u64 = args[4].parse()?;
    let entries = parse_entries(&args[8])?;
    let mut system = start(&args)?;

    let mut stats: Vec<Stats> = entries.iter().map(|_| Stats::default()).collect();
    let mut stack: Vec<Active> = Vec::new();
    let mut blits = 0u64;
    let mut flips = 0u64;
    let start_cycles = system.cycles();
    let end_frame = system.frame() + frames;
    let mut page = system.bus().reg(regs::LCDC) & 0x40;
    // Return addresses each entry was called from.
    let mut callers: Vec<BTreeMap<u16, u64>> = entries.iter().map(|_| BTreeMap::new()).collect();

    while system.frame() < end_frame {
        let main_level = system.cpu().irq_depth == 0 && !system.cpu().halted;
        if main_level {
            let pc = system.cpu().pc;
            for (index, &(bank, entry_pc)) in entries.iter().enumerate() {
                if pc == entry_pc && mapped(&system, pc, bank) {
                    let sp = system.cpu().sp;
                    let ret = u16::from_be_bytes([
                        system.bus().peek(sp),
                        system.bus().peek(sp.wrapping_add(1)),
                    ]);
                    *callers[index].entry(ret).or_default() += 1;
                    stack.push(Active {
                        entry: index,
                        sp,
                        cycles: system.cycles(),
                        blits,
                    });
                }
            }
        }
        system.take_write_log();
        let info = system.step();
        if let Some(op) = info.unknown_opcode {
            return Err(format!("unknown opcode {op:02X} at {:04X}", system.cpu().last_pc).into());
        }
        let hits = system.take_write_log();
        for hit in &hits {
            if hit.addr == regs::DMC && hit.value & 0x80 != 0 {
                blits += 1;
            }
        }
        if main_level && info.took_interrupt.is_none() {
            for active in &stack {
                let set = &mut stats[active.entry].writes;
                for hit in &hits {
                    // Skip the register file, SFRs and the stack page.
                    if hit.addr >= 0x80 && !(0x0300..0x0400).contains(&hit.addr) {
                        set.insert(hit.addr);
                    }
                }
            }
        }
        // Pop routines whose `ret` just ran at main level.
        while let Some(top) = stack.last() {
            if system.cpu().irq_depth == 0 && system.cpu().sp == top.sp.wrapping_add(2) {
                let top = stack.pop().ok_or("empty stack")?;
                let entry = &mut stats[top.entry];
                entry.calls += 1;
                entry.cycles += system.cycles() - top.cycles;
                entry.blits += blits - top.blits;
            } else {
                break;
            }
        }
        let new_page = system.bus().reg(regs::LCDC) & 0x40;
        if new_page != page {
            page = new_page;
            flips += 1;
        }
    }
    let total = system.cycles() - start_cycles;
    println!("{frames} vblanks, {total} cycles, {blits} blits, {flips} page flips");
    for (index, &(bank, pc)) in entries.iter().enumerate() {
        let entry = &stats[index];
        let from: Vec<String> = callers[index]
            .iter()
            .map(|(ret, n)| format!("{ret:04X}x{n}"))
            .collect();
        println!(
            "{bank:02X}:{pc:04X} calls {:5} cycles {:5.1}% ({:7}/call) blits {:5} from [{}]\n    writes {}",
            entry.calls,
            100.0 * entry.cycles as f64 / total as f64,
            entry.cycles.checked_div(entry.calls).unwrap_or(0),
            entry.blits,
            from.join(" "),
            ranges(&entry.writes)
        );
    }
    Ok(())
}

/// Routine entries written `BANK:PC[,BANK:PC...]`, in hex.
fn parse_entries(text: &str) -> Result<Vec<(u8, u16)>, Box<dyn Error>> {
    text.split(',')
        .map(|item| {
            let (bank, pc) = item.split_once(':').ok_or("entry must be BANK:PC")?;
            Ok((u8::from_str_radix(bank, 16)?, u16::from_str_radix(pc, 16)?))
        })
        .collect::<Result<_, Box<dyn Error>>>()
}

/// The machine from the command line: BIOS, cartridge with its patches,
/// the save state, the CPU speed, DMA timing and the buttons held, with
/// every write logged.
fn start(args: &[String]) -> Result<System, Box<dyn Error>> {
    let mut system =
        System::with_registry(Bios::find_in_dir(Path::new(&args[1]))?, gc_enhance::REGISTRY);
    let patches = gc_enhance::patches::resolve(args.get(9..).unwrap_or_default())?;
    system.insert_cart(0, Cart::load(Path::new(&args[2]))?.with_patches(&patches)?);
    system.load_state(&std::fs::read(&args[3])?)?;
    system.set_overclock(args[5].parse()?);
    system.set_dma_timing(args[6] == "1");
    system.input_mut().buttons = parse_buttons(&args[7])?;
    system.input_mut().stylus = None;
    system.set_write_watches(vec![(0x0000, 0xFFFF)]);
    system.set_write_log(true);
    Ok(system)
}
