use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write as _;
use std::path::PathBuf;

use gc_core::graphics::DmaBlit;
use gc_core::memory::{Bank, BankSource};
use gc_core::{Bios, Cart, System};

fn mapped(system: &System, pc: u16, bank: u8) -> bool {
    let window = usize::from((pc - 0x2000) >> 13);
    system.bus.banks[window]
        == (Bank {
            source: BankSource::Cart(0),
            offset: u32::from(bank) << 13,
        })
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = PathBuf::from(std::env::var_os("GC_ROM_DIR").ok_or("GC_ROM_DIR missing")?);
    let state = PathBuf::from(std::env::var_os("GC_SONIC_SCENE_STATE").ok_or("state missing")?);
    let output = PathBuf::from(std::env::var_os("GC_PROBE_OUTPUT").ok_or("output missing")?);
    let high = std::env::args().nth(1).as_deref() != Some("physics");
    let bios = Bios::find_in_dir(&dir)?;
    let sonic = Cart::load(&dir.join("Sonic Jam (1998) (71-734).tgc"))?;
    let quiz = Cart::load(&dir.join("Quiz Wiz - Cyber Trivia (1997) (71-524).tgc"))?;
    let physics = gc_core::patches::find("sonic-jam/physics").unwrap();
    let refresh = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
    let patches = if high { vec![physics, refresh] } else { vec![physics] };
    let mut system = System::new(bios);
    system.insert_cart(0, sonic.with_patches(&patches)?);
    system.insert_cart(1, quiz);
    system.set_dma_timing(true);
    system.load_state(&std::fs::read(state)?)?;
    system.set_overclock(if high { 800 } else { 200 });
    system.bus.input.buttons = 0;
    system.bus.input.stylus = None;
    system.set_graphics_tracing(true);
    println!(
        "start frame {} pc {:04X}, pos {:02X?}, object slots {:02X?}, object state {:02X?}",
        system.frame,
        system.cpu.pc,
        &system.bus.ram[0xFC..0x100],
        &system.bus.ram[0xCC..0xD1],
        &system.bus.ram[0x27C..0x2B7]
    );
    let mut raw = Vec::new();
    let mut log = String::new();
    let mut groups = BTreeMap::<(usize, u16, u16), usize>::new();
    let mut used = 0;
    let mut page = system.bus.ram[0x94];
    let mut dispatches = Vec::new();
    let mut flips = 0;
    let start_frame = system.frame;
    while system.frame < start_frame + 60 {
        let frame = system.frame;
        let pc = system.cpu.pc;
        let is_dispatch = pc == 0x602E && mapped(&system, pc, 0x26);
        let info = system.step();
        if let Some(op) = info.unknown_opcode {
            return Err(format!("unknown opcode {op:02X} at {pc:04X}").into());
        }
        if is_dispatch && !info.halted && info.took_interrupt.is_none() {
            dispatches.push(system.cpu.pc == 0x60C1);
        }
        let trace = system.bus.graphics_trace().unwrap();
        if system.frame != frame {
            let completed = trace.completed().unwrap();
            for blit in &completed.blits[used..] {
                record(blit, &mut groups, &mut log);
            }
            used = 0;
            raw.extend_from_slice(&system.framebuffer[..]);
        }
        let current = trace.current();
        for blit in &current.blits[used..] {
            record(blit, &mut groups, &mut log);
        }
        used = current.blits.len();
        if page != system.bus.ram[0x94] {
            page = system.bus.ram[0x94];
            flips += 1;
            println!(
                "flip {flips} frame {} dispatch {dispatches:?} slots {:02X?} objects {:02X?} groups {groups:?}",
                system.frame,
                &system.bus.ram[0xCC..0xD1],
                &system.bus.ram[0x27C..0x29F]
            );
            writeln!(log, "FLIP {flips} frame {} dispatch {dispatches:?}", system.frame)?;
            groups.clear();
            dispatches.clear();
        }
    }
    std::fs::write(output.with_extension("raw"), raw)?;
    std::fs::write(output.with_extension("txt"), log)?;
    println!("frames {} flips {flips}", system.frame - start_frame);
    Ok(())
}

fn record(blit: &DmaBlit, groups: &mut BTreeMap<(usize, u16, u16), usize>, log: &mut String) {
    if matches!(blit.source.region, gc_core::graphics::DmaRegion::CartridgeRom(_)) {
        *groups
            .entry((blit.source.base, blit.width, blit.height))
            .or_default() += 1;
        if blit.width <= 64 && blit.height <= 64 {
            writeln!(
                log,
                "  src {:06X} base {:06X} size {}x{} pos {},{} pal {:02X} bounds {:?}",
                blit.source.address(),
                blit.source.base,
                blit.width,
                blit.height,
                blit.destination_x,
                blit.destination_y,
                blit.palette,
                blit.destination_bounds
            )
            .unwrap();
        }
    }
}
