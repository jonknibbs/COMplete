//! Measure display and DMA activity in 300 frames from a CLI save state.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

use gc_core::crc32::crc32;
use gc_core::{Bios, Cart, System, button, regs};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut system = start(&args)?;
    system.set_graphics_tracing(true);

    let start_frame = system.frame();
    let start_cycles = system.cycles();
    let mut old_page = system.bus().reg(regs::LCDC) & 0x40;
    let mut old_crc = crc32(&system.framebuffer()[..]);
    let mut flips = Vec::new();
    let mut flip_windows = [0u64; 3];
    let mut changed_windows = [0u64; 3];
    let mut halted = 0u64;
    let mut unknown = 0u64;
    let mut irq = BTreeMap::<u16, u64>::new();
    let mut blits = 0usize;
    let mut pixels = 0u64;
    let mut frames_with_blits = 0usize;

    while system.frame() < start_frame + 300 {
        let frame = system.frame();
        let info = system.step();
        if info.halted {
            halted += u64::from(info.cycles);
        }
        if info.unknown_opcode.is_some() {
            unknown += 1;
        }
        if let Some(vector) = info.took_interrupt {
            *irq.entry(vector).or_default() += 1;
        }
        let page = system.bus().reg(regs::LCDC) & 0x40;
        if page != old_page {
            flips.push((system.cycles(), system.frame()));
            if system.frame() < start_frame + 300 {
                flip_windows[((system.frame() - start_frame) / 100) as usize] += 1;
            }
            old_page = page;
        }
        if frame != system.frame() {
            let crc = crc32(&system.framebuffer()[..]);
            if crc != old_crc {
                changed_windows[((system.frame() - start_frame - 1) / 100) as usize] += 1;
            }
            old_crc = crc;
            let finished = system
                .bus()
                .graphics_trace()
                .and_then(|trace| trace.completed())
                .ok_or("missing completed graphics frame")?;
            if !finished.blits.is_empty() {
                frames_with_blits += 1;
            }
            for blit in &finished.blits {
                blits += 1;
                pixels += u64::from(blit.width) * u64::from(blit.height);
            }
        }
    }

    let cycles = system.cycles() - start_cycles;
    println!(
        "frames {start_frame}..{}, cycles {cycles}, halted {halted} ({:.2}%), unknown {unknown}",
        system.frame(),
        100.0 * halted as f64 / cycles as f64
    );
    println!(
        "page-bit changes {}, changed vblanks {}, final framebuffer CRC32 {old_crc:08X}",
        flips.len(),
        changed_windows.iter().sum::<u64>()
    );
    println!("100-vblank windows: flips {flip_windows:?}, changed {changed_windows:?}");
    print_flip_gaps(&flips, cycles);
    println!(
        "interrupt vectors {irq:?}; DMA blits {blits}, requested pixels {pixels}, frames with blits {frames_with_blits}"
    );
    Ok(())
}

/// The machine from the command line: BIOS, cartridge with its patches,
/// the save state, the overclock and the button held.
fn start(args: &[String]) -> Result<System, Box<dyn Error>> {
    if args.len() < 5 {
        return Err(
            "usage: cartridge_timing ROM_DIR CART STATE idle|right [OVERCLOCK_PERCENT [PATCH_ID...]]"
                .into(),
        );
    }

    let mut system =
        System::with_registry(Bios::find_in_dir(Path::new(&args[1]))?, gc_enhance::REGISTRY);
    if let Some(percent) = args.get(5) {
        system.set_overclock(percent.parse()?);
    }
    let patches = gc_enhance::patches::resolve(args.get(6..).unwrap_or_default())?;
    system.insert_cart(0, Cart::load(Path::new(&args[2]))?.with_patches(&patches)?);
    system.load_state(&std::fs::read(&args[3])?)?;
    system.input_mut().buttons = match args[4].as_str() {
        "idle" => 0,
        "right" => button::RIGHT,
        _ => return Err("input must be idle or right".into()),
    };
    system.input_mut().stylus = None;
    Ok(system)
}

/// The spacing of the page flips `flips` (cycle, vblank) over `cycles`.
fn print_flip_gaps(flips: &[(u64, u64)], cycles: u64) {
    if flips.len() >= 2 {
        let mut frame_gaps = BTreeMap::new();
        let mut min_cycles = u64::MAX;
        let mut max_cycles = 0;
        for pair in flips.windows(2) {
            let gap = pair[1].0 - pair[0].0;
            min_cycles = min_cycles.min(gap);
            max_cycles = max_cycles.max(gap);
            *frame_gaps.entry(pair[1].1 - pair[0].1).or_insert(0) += 1;
        }
        let first = flips[0].0;
        let last = flips[flips.len() - 1].0;
        println!(
            "page changes/s: {:.3} whole window, {:.3} between first and last",
            flips.len() as f64 * 5_529_600.0 / cycles as f64,
            (flips.len() - 1) as f64 * 5_529_600.0 / (last - first) as f64
        );
        println!("cycle gaps {min_cycles}..{max_cycles}; vblank gaps {frame_gaps:?}");
    }
}
