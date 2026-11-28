//! Probe Sonic rendering and compare stock and high-refresh movement runs.
//!
//! This is an investigation tool, not a complete renderer or gameplay fix.

use std::error::Error;
use std::path::Path;

use gc_core::cpu::Bus;
use gc_core::crc32::crc32;
use gc_core::memory::{Bank, BankSource};
use gc_core::{Bios, Cart, StopReason, System, button};

const SONIC_CRC: u32 = 0x8B4A_63F9;
const SONIC_SIZE: usize = 0x20_0000;
const DEFAULT_ENTRY_BANK: u8 = 0x20;
const DEFAULT_ENTRY_PC: u16 = 0x4C64;
const STEP_LIMIT: usize = 5_000_000;

#[derive(Clone, Copy)]
struct Options {
    dma_timing: bool,
    physics: bool,
    high_refresh: bool,
    rate_check_frames: Option<u64>,
    samples: usize,
    entry_bank: u8,
    entry_pc: u16,
}

struct Run {
    steps: usize,
    cycles: u64,
    blits: usize,
    player_updates: usize,
}

struct RateCheck {
    flips: u64,
    animation_changes: u64,
    animation_ticks: u64,
    cycles: u64,
    before: [u8; 3],
    after: [u8; 3],
    start_position: u16,
    end_position: u16,
    writes: Vec<(u16, String, u16, u8)>,
    timer_calls: Vec<(u16, u8, u8)>,
}

fn mapped(system: &System, pc: u16, bank: u8) -> bool {
    if !(0x2000..0xA000).contains(&pc) {
        return false;
    }
    let window = usize::from((pc - 0x2000) >> 13);
    system.bus().banks[window]
        == (Bank {
            source: BankSource::Cart(0),
            offset: u32::from(bank) << 13,
        })
}

fn boot(bios: Bios, cart: Cart, options: Options) -> Result<System, Box<dyn Error>> {
    let mut system = System::new(bios);
    system.set_dma_timing(options.dma_timing);
    if options.physics {
        system.set_overclock(200);
    }
    system.insert_cart(0, cart);
    while system.frame() < 3100 {
        let frame = system.frame();
        system.bus_mut().input.buttons = if [2150..2160, 2450..2460, 2650..2660]
            .iter()
            .any(|range| range.contains(&frame))
        {
            button::A
        } else {
            0
        };
        if (1200..1260).contains(&frame) {
            system.bus_mut().input.set_stylus_pixel(30, 40);
        } else {
            system.bus_mut().input.stylus = None;
        }
        if system.run_frame() != StopReason::Done {
            return Err(format!("boot stopped at frame {}", system.frame()).into());
        }
    }
    system.bus_mut().input.buttons = button::RIGHT;
    system.bus_mut().input.stylus = None;
    Ok(system)
}

fn find_entry(system: &mut System, bank: u8, pc: u16) -> Result<(), Box<dyn Error>> {
    for _ in 0..STEP_LIMIT {
        if system.cpu().pc == pc && mapped(system, pc, bank) && !system.cpu().halted {
            return Ok(());
        }
        let info = system.step();
        if let Some(op) = info.unknown_opcode {
            return Err(format!("unknown opcode {op:02X} at {:04X}", system.cpu().last_pc).into());
        }
    }
    Err(format!("timed out searching for Sonic routine {bank:02X}:{pc:04X}").into())
}

fn run_until(
    system: &mut System,
    done: impl Fn(&System) -> bool,
    description: &str,
) -> Result<Run, Box<dyn Error>> {
    let start = system.cycles();
    let mut completed_blits = 0;
    let mut player_updates = 0;
    system.set_graphics_tracing(true);
    for steps in 1..=STEP_LIMIT {
        let frame = system.frame();
        let player_update = system.cpu().pc == 0x6724 && mapped(system, 0x6724, 0x29);
        let info = system.step();
        if player_update && !info.halted && info.took_interrupt.is_none() {
            player_updates += 1;
        }
        if let Some(op) = info.unknown_opcode {
            return Err(format!("unknown opcode {op:02X} at {:04X}", system.cpu().last_pc).into());
        }
        if system.frame() != frame {
            let trace = system
                .bus()
                .graphics_trace()
                .ok_or("graphics trace disappeared")?;
            completed_blits += trace
                .completed()
                .ok_or("missing completed graphics trace")?
                .blits
                .len();
        }
        if done(system) {
            let trace = system
                .bus()
                .graphics_trace()
                .ok_or("graphics trace disappeared")?;
            let run = Run {
                steps,
                cycles: system.cycles() - start,
                blits: completed_blits + trace.current().blits.len(),
                player_updates,
            };
            system.set_graphics_tracing(false);
            return Ok(run);
        }
    }
    Err(format!("timed out waiting for {description}").into())
}

fn run_routine(system: &mut System) -> Result<Run, Box<dyn Error>> {
    let entry_sp = system.cpu().sp;
    run_until(
        system,
        |system| {
            system.cpu().sp == entry_sp.wrapping_add(2)
                && system.bus().peek(system.cpu().last_pc) == 0xF8
        },
        "drawing routine to return",
    )
}

fn run_to_flip(system: &mut System) -> Result<Run, Box<dyn Error>> {
    run_until(
        system,
        |system| system.cpu().pc == 0x55BD && mapped(system, 0x55BD, 0x20),
        "20:55BD page-flip stub",
    )
}

fn run_rate_check(
    bios: &Bios,
    cart: &Cart,
    snapshot: &[u8],
    options: Options,
    speed: u32,
    frames: u64,
) -> Result<RateCheck, Box<dyn Error>> {
    let mut system = System::new(bios.clone());
    system.set_dma_timing(options.dma_timing);
    system.insert_cart(0, cart.clone());
    system.load_state(snapshot)?;
    system.set_overclock(speed);
    system.bus_mut().write_watches = vec![
        (0xE7, 0xE7),
        (0xFC, 0xFF),
        (0x020E, 0x020E),
        (0x027A, 0x027A),
        (0x02C4, 0x02C4),
    ];

    let start_frame = system.frame();
    let start_cycles = system.cycles();
    let mut current_page = system.bus().ram[0x94];
    let start_values = [
        system.bus().ram[0x027A],
        system.bus().ram[0x02C4],
        system.bus().ram[0x020E],
    ];
    let start_position = u16::from_be_bytes([system.bus().ram[0xFC], system.bus().ram[0xFD]]);
    let mut end_position = start_position;
    let mut flips = 0;
    let mut animation_changes = 0;
    let mut animation_ticks = 0;
    let mut steps = 0;
    let mut writes = Vec::new();
    let mut timer_calls = Vec::new();
    while system.frame() < start_frame + frames {
        if system.cpu().pc == 0x55BD && mapped(&system, 0x55BD, 0x20) && !system.cpu().halted {
            end_position = u16::from_be_bytes([system.bus().ram[0xFC], system.bus().ram[0xFD]]);
        }
        if system.cpu().pc == 0x68CF && mapped(&system, 0x68CF, 0x24) && timer_calls.len() < 32 {
            let sp = system.cpu().sp;
            let return_pc =
                u16::from_be_bytes([system.bus().peek(sp), system.bus().peek(sp.wrapping_add(1))]);
            timer_calls.push((return_pc, system.cpu().r(0), system.bus().ram[0x020E]));
        }
        let old_animation = system.bus().ram[0xE7];
        let old_animation_elapsed = system.bus().ram[0xE6];
        let info = system.step();
        animation_changes += u64::from(system.bus().ram[0xE7] != old_animation);
        animation_ticks += u64::from(
            system.cpu().last_pc == 0x6028
                && mapped(&system, 0x6028, 0x23)
                && info.took_interrupt.is_none()
                && !info.halted
                && system.bus().ram[0xE6] == old_animation_elapsed.wrapping_add(1),
        );
        steps += 1;
        if steps > 50_000_000 {
            return Err("timed out during rate check".into());
        }
        if let Some(op) = info.unknown_opcode {
            return Err(format!("unknown opcode {op:02X} at {:04X}", system.cpu().last_pc).into());
        }
        if let Some(hit) = system.bus_mut().watch_hit.take() {
            let pc = system.cpu().last_pc;
            let bank = if (0x2000..0xA000).contains(&pc) {
                let window = usize::from((pc - 0x2000) >> 13);
                let mapping = system.bus().banks[window];
                match mapping.source {
                    BankSource::Cart(_) => format!("{:02X}", mapping.offset >> 13),
                    BankSource::Kernel => format!("K{:02X}", mapping.offset >> 13),
                }
            } else {
                "??".to_owned()
            };
            if writes.len() < 64 || hit.addr == 0x020E {
                writes.push((hit.addr, bank, pc, hit.value));
            }
        }
        if system.bus().ram[0x94] != current_page {
            current_page = system.bus().ram[0x94];
            flips += 1;
        }
    }

    Ok(RateCheck {
        flips,
        animation_changes,
        animation_ticks,
        cycles: system.cycles() - start_cycles,
        before: start_values,
        after: [
            system.bus().ram[0x027A],
            system.bus().ram[0x02C4],
            system.bus().ram[0x020E],
        ],
        start_position,
        end_position,
        writes,
        timer_calls,
    })
}

fn changed_addresses(before: &[u8], after: &[u8], base: usize) -> Vec<usize> {
    before
        .iter()
        .zip(after)
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some(base + i))
        .collect()
}

fn changed_pixels(before: &[u8], after: &[u8]) -> usize {
    before
        .iter()
        .zip(after)
        .map(|(&a, &b)| {
            [0, 2, 4, 6]
                .into_iter()
                .filter(|&shift| ((a ^ b) >> shift) & 3 != 0)
                .count()
        })
        .sum()
}

fn replay(
    bios: &Bios,
    cart: &Cart,
    snapshot: &[u8],
    options: Options,
    speed: u32,
    entry_bank: u8,
    entry_pc: u16,
) -> Result<(System, Run), Box<dyn Error>> {
    let mut sandbox = System::new(bios.clone());
    sandbox.set_dma_timing(options.dma_timing);
    sandbox.set_overclock(speed);
    sandbox.insert_cart(0, cart.clone());
    sandbox.load_state(snapshot)?;
    if sandbox.cpu().pc != entry_pc || !mapped(&sandbox, entry_pc, entry_bank) {
        return Err("snapshot is not at the expected Sonic drawing entry".into());
    }
    let result = run_routine(&mut sandbox)?;
    Ok((sandbox, result))
}

fn probe(bios: Bios, cart: Cart, options: Options) -> Result<(), Box<dyn Error>> {
    let info = bios.info();
    if !info.internal_known() || !info.kernel_known() {
        return Err("probe requires the known internal and external BIOS revisions".into());
    }
    if cart.original_crc != SONIC_CRC || cart.file_size != SONIC_SIZE {
        return Err("probe requires Sonic Jam CRC32 8B4A63F9, size 0x200000".into());
    }
    let mut patches = Vec::new();
    if options.physics {
        patches.push(gc_core::patches::find("sonic-jam/physics").ok_or("physics patch missing")?);
    }
    if options.high_refresh {
        patches.push(
            gc_core::patches::find("sonic-jam/high-refresh-movement")
                .ok_or("high-refresh patch missing")?,
        );
    }
    let cart = if patches.is_empty() {
        cart
    } else {
        cart.with_patches(&patches)?
    };
    if let Some(frames) = options.rate_check_frames {
        let initial = boot(bios.clone(), cart.clone(), options)?;
        let snapshot = initial.save_state();
        println!(
            "Rate check over {frames} vblanks with {} DMA timing, physics patch {}, high-refresh patch {}; starting at frame {}",
            if options.dma_timing {
                "timed"
            } else {
                "instant"
            },
            if options.physics { "on" } else { "off" },
            if options.high_refresh { "on" } else { "off" },
            initial.frame()
        );
        for speed in [100, 800] {
            let result = run_rate_check(&bios, &cart, &snapshot, options, speed, frames)?;
            let rate = result.flips as f64 * gc_core::system::REFRESH_UHZ as f64
                / (frames as f64 * 1_000_000.0);
            println!(
                "  {speed}%: {} page flips ({rate:.2}/s), {} animation changes/{} ticks, {} machine cycles; \
                 $FC:$FD {:04X}>{:04X}, \
                 $027A {:02X}>{:02X}, $02C4 {:02X}>{:02X}, $020E {:02X}>{:02X}",
                result.flips,
                result.animation_changes,
                result.animation_ticks,
                result.cycles,
                result.start_position,
                result.end_position,
                result.before[0],
                result.after[0],
                result.before[1],
                result.after[1],
                result.before[2],
                result.after[2]
            );
            for address in [0xE7, 0xFC, 0xFD, 0x020E, 0x027A, 0x02C4] {
                let sites = result
                    .writes
                    .iter()
                    .filter(|&&(written, _, _, _)| usize::from(written) == address)
                    .take(8)
                    .map(|&(_, ref bank, pc, value)| format!("{bank}:{pc:04X}={value:02X}"))
                    .collect::<Vec<_>>();
                println!("    writes to ${address:04X}: {sites:?}");
            }
            println!(
                "    timer calls (return PC, r0, old timer): {:?}",
                result.timer_calls
            );
        }
        return Ok(());
    }
    let mut live = boot(bios.clone(), cart.clone(), options)?;
    let reference_speed = live.overclock();
    println!(
        "DMA timing: {}; physics: {}; authoritative CPU: {}%; routine {:02X}:{:04X}",
        options.dma_timing, options.physics, reference_speed, options.entry_bank, options.entry_pc
    );

    for sample in 1..=options.samples {
        find_entry(&mut live, options.entry_bank, options.entry_pc)?;
        let frame = live.frame();
        let snapshot = live.save_state();
        let before_ram = live.bus().ram;
        let before_ext = live.bus().ext_ram.clone();
        let before_vram = live.bus().vram.clone();

        let (mut same_speed, same_run) = replay(
            &bios,
            &cart,
            &snapshot,
            options,
            reference_speed,
            options.entry_bank,
            options.entry_pc,
        )?;
        if live.save_state() != snapshot {
            return Err("isolated replay changed the live machine".into());
        }
        let live_run = run_routine(&mut live)?;
        let same_state = same_speed.save_state() == live.save_state();

        let ram = changed_addresses(&before_ram, &live.bus().ram, 0);
        let ext = changed_addresses(&before_ext[..], &live.bus().ext_ram[..], 0xE000);
        let pages: Vec<_> = (0..2)
            .map(|page| {
                let start = page * 0x2000;
                let end = start + 8000;
                changed_pixels(&before_vram[start..end], &live.bus().vram[start..end])
            })
            .collect();
        println!(
            "\nsample {sample}, entry frame {frame}: reference {} steps, {} machine cycles, {} blits",
            live_run.steps, live_run.cycles, live_run.blits
        );
        println!(
            "  same-speed sandbox: {} steps, {} cycles, {} blits; full state {}",
            same_run.steps,
            same_run.cycles,
            same_run.blits,
            if same_state { "identical" } else { "DIFFERS" }
        );
        if !same_state {
            let ram_diff = changed_addresses(&live.bus().ram, &same_speed.bus().ram, 0);
            let vram_diff = changed_addresses(&live.bus().vram[..], &same_speed.bus().vram[..], 0);
            let ext_diff = changed_addresses(
                &live.bus().ext_ram[..],
                &same_speed.bus().ext_ram[..],
                0xE000,
            );
            println!(
                "  WARNING: live cycles {}, sandbox cycles {}; differing bytes: RAM {}, VRAM {}, extended RAM {}",
                live.cycles(),
                same_speed.cycles(),
                ram_diff.len(),
                vram_diff.len(),
                ext_diff.len()
            );
            println!(
                "  first differing RAM addresses: {:?}",
                ram_diff
                    .iter()
                    .take(24)
                    .map(|a| format!("{a:04X}"))
                    .collect::<Vec<_>>()
            );
        }
        println!(
            "  changed screen pixels by VRAM page: {pages:?}; RAM bytes: {}, extended RAM bytes: {}",
            ram.len(),
            ext.len()
        );
        println!(
            "  first changed RAM addresses >= 0080: {:?}; extended RAM addresses: {:?}",
            ram.iter()
                .filter(|&&a| a >= 0x80)
                .take(24)
                .map(|a| format!("{a:04X}"))
                .collect::<Vec<_>>(),
            ext.iter()
                .take(24)
                .map(|a| format!("{a:04X}"))
                .collect::<Vec<_>>()
        );
        println!(
            "  RAM changes: {:?}",
            ram.iter()
                .filter(|&&a| a >= 0x80)
                .map(|&address| {
                    format!(
                        "{address:04X}:{:02X}>{:02X}",
                        before_ram[address],
                        live.bus().ram[address]
                    )
                })
                .collect::<Vec<_>>()
        );

        let mut fast_replays = Vec::new();
        for speed in [200, 400, 800] {
            let (fast, run) = replay(
                &bios,
                &cart,
                &snapshot,
                options,
                speed,
                options.entry_bank,
                options.entry_pc,
            )?;
            let page_diffs: Vec<_> = (0..2)
                .map(|page| {
                    let start = page * 0x2000;
                    let end = start + 8000;
                    changed_pixels(&live.bus().vram[start..end], &fast.bus().vram[start..end])
                })
                .collect();
            let different_bytes =
                changed_addresses(&live.bus().vram[..], &fast.bus().vram[..], 0).len();
            println!(
                "  sandbox {speed}%: {} steps, {} cycles, {} blits, page pixel differences {page_diffs:?}, VRAM byte differences {different_bytes}, CRC32 {:08X}",
                run.steps,
                run.cycles,
                run.blits,
                crc32(&fast.bus().vram[..])
            );
            fast_replays.push((speed, fast, run.cycles));
        }

        let live_tail = run_to_flip(&mut live)?;
        let same_tail = run_to_flip(&mut same_speed)?;
        println!(
            "  from routine return to page-flip stub: reference {} steps, {} cycles, {} blits, {} player-update entries",
            live_tail.steps, live_tail.cycles, live_tail.blits, live_tail.player_updates
        );
        println!(
            "  same-speed tail: {} steps, {} cycles, {} blits, {} player-update entries, {} VRAM byte differences",
            same_tail.steps,
            same_tail.cycles,
            same_tail.blits,
            same_tail.player_updates,
            changed_addresses(&live.bus().vram[..], &same_speed.bus().vram[..], 0).len()
        );
        for (speed, mut fast, draw_cycles) in fast_replays {
            let tail = run_to_flip(&mut fast)?;
            let diff = changed_addresses(&live.bus().vram[..], &fast.bus().vram[..], 0).len();
            let combined_cycles = draw_cycles + tail.cycles;
            println!(
                "  sandbox {speed}% tail: {} steps, {} cycles, {} blits, {} player-update entries, {diff} VRAM byte differences; combined {combined_cycles} cycles",
                tail.steps, tail.cycles, tail.blits, tail.player_updates
            );
        }
    }
    println!(
        "\nThe tail may execute game logic; this probe does not isolate a complete renderer or add motion."
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let rom_dir = args
        .next()
        .ok_or(
            "usage: sonic_renderer_probe ROM_DIR [--routine BANK:PC] [--dma-timing] [--physics] [--high-refresh] [--rate-check VBLANKS] [--samples N]",
        )?;
    let mut options = Options {
        dma_timing: false,
        physics: false,
        high_refresh: false,
        rate_check_frames: None,
        samples: 3,
        entry_bank: DEFAULT_ENTRY_BANK,
        entry_pc: DEFAULT_ENTRY_PC,
    };
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--dma-timing") => options.dma_timing = true,
            Some("--physics") => options.physics = true,
            Some("--high-refresh") => options.high_refresh = true,
            Some("--rate-check") => {
                options.rate_check_frames = Some(
                    args.next()
                        .ok_or("--rate-check requires a vblank count")?
                        .to_str()
                        .ok_or("invalid --rate-check value")?
                        .parse()?,
                );
                if !options
                    .rate_check_frames
                    .is_some_and(|frames| (1..=300).contains(&frames))
                {
                    return Err("--rate-check must be between 1 and 300 vblanks".into());
                }
            }
            Some("--routine") => {
                let target = args
                    .next()
                    .ok_or("--routine requires a bank:address pair such as 24:601E")?;
                let target = target
                    .to_str()
                    .ok_or("--routine target is not valid UTF-8")?;
                let (bank, pc) = target
                    .split_once(':')
                    .ok_or("--routine target must be bank:address")?;
                options.entry_bank = u8::from_str_radix(bank, 16)
                    .map_err(|_| "--routine bank must be hexadecimal")?;
                options.entry_pc = u16::from_str_radix(pc, 16)
                    .map_err(|_| "--routine address must be hexadecimal")?;
            }
            Some("--samples") => {
                options.samples = args
                    .next()
                    .ok_or("--samples requires a positive integer")?
                    .to_str()
                    .ok_or("invalid --samples value")?
                    .parse()?;
                if !(1..=100).contains(&options.samples) {
                    return Err("--samples must be between 1 and 100".into());
                }
            }
            _ => return Err(format!("unknown argument: {}", arg.to_string_lossy()).into()),
        }
    }
    let rom_dir = Path::new(&rom_dir);
    let bios = Bios::find_in_dir(rom_dir)?;
    let cart = Cart::load(&rom_dir.join("Sonic Jam (1998) (71-734).tgc"))?;
    probe(bios, cart, options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scene_options(dma_timing: bool) -> Options {
        Options {
            dma_timing,
            physics: false,
            high_refresh: false,
            rate_check_frames: None,
            samples: 1,
            entry_bank: DEFAULT_ENTRY_BANK,
            entry_pc: DEFAULT_ENTRY_PC,
        }
    }

    #[test]
    fn high_refresh_scene_animations_follow_native_time() {
        let Some((bios, original)) = sonic_rom_fixture() else {
            return;
        };
        let physics = gc_core::patches::find("sonic-jam/physics").unwrap();
        let refresh = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let reference = original.clone().with_patches(&[physics]).unwrap();
        let fast = original.clone().with_patches(&[physics, refresh]).unwrap();
        // Ring rotation, scrolling scenery, background phase, pickup sparkle,
        // enemy state, and the lifetime of scattered rings.
        let clocks = [0x025D, 0x0258, 0x02C5, 0x0257, 0x0288, 0x0272];
        for dma in [false, true] {
            let snapshot = boot(bios.clone(), original.clone(), scene_options(dma))
                .unwrap()
                .save_state();
            let mut runs = Vec::new();
            for (cart, speed) in [(&reference, 200), (&fast, 800)] {
                let mut system = System::new(bios.clone());
                system.set_dma_timing(dma);
                system.insert_cart(0, cart.clone());
                system.load_state(&snapshot).unwrap();
                system.set_overclock(speed);
                system.bus.input.buttons = 0;
                system.bus.ram[0x0256] = 1;
                system.bus.ram[0x0257] = 0;
                system.bus.ram[0x0272] = 1;
                system.bus.write_watches = clocks.iter().map(|&a| (a, a)).collect();
                let until = system.frame + 60;
                let mut writes = [0u64; 6];
                let mut flips = 0;
                let mut page = system.bus.ram[0x94];
                while system.frame < until {
                    // Draw-only dispatcher runs write enemy state and
                    // then undo it; count only writes that persist.
                    let draw_only = system.sonic_draw_only_active();
                    let info = system.step();
                    assert!(info.unknown_opcode.is_none());
                    if let Some(hit) = system.bus.watch_hit.take()
                        && !draw_only
                    {
                        let index = clocks.iter().position(|&a| a == hit.addr).unwrap();
                        writes[index] += 1;
                    }
                    if page != system.bus.ram[0x94] {
                        page = system.bus.ram[0x94];
                        flips += 1;
                    }
                }
                println!(
                    "timed DMA={dma}, CPU={speed}%: scene clock writes {writes:?}, {flips} flips"
                );
                runs.push((writes, flips));
            }
            for (index, addr) in clocks.iter().enumerate() {
                assert!(runs[0].0[index] > 0, "clock {addr:04X} was not exercised");
                assert!(
                    runs[0].0[index].abs_diff(runs[1].0[index]) <= 2,
                    "scene clock {addr:04X} accelerated: {:?}",
                    runs
                );
            }
            assert!(
                runs[1].1 > runs[0].1 * 2,
                "rendering was paced instead of logic"
            );
        }
    }

    /// The object dispatcher (`26:602E`) draws enemies as well as moving
    /// them. Extra renders must still draw them, or they flicker, and must
    /// place moving enemies between native steps, or they judder.
    #[test]
    fn high_refresh_draws_enemies_on_extra_renders() {
        let Some((bios, original)) = sonic_rom_fixture() else {
            return;
        };
        let physics = gc_core::patches::find("sonic-jam/physics").unwrap();
        let refresh = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let reference = original.clone().with_patches(&[physics]).unwrap();
        let fast = original.clone().with_patches(&[physics, refresh]).unwrap();
        let snapshot = boot(bios.clone(), original.clone(), scene_options(true))
            .unwrap()
            .save_state();
        let mut drawing_calls = Vec::new();
        let mut world_positions = Vec::new();
        for (cart, speed) in [(&reference, 200), (&fast, 800)] {
            let mut system = System::new(bios.clone());
            system.set_dma_timing(true);
            system.insert_cart(0, cart.clone());
            system.load_state(&snapshot).unwrap();
            system.set_overclock(speed);
            system.set_graphics_tracing(true);
            let start = system.frame;
            let mut dispatcher: Option<(u16, usize)> = None;
            let mut calls = 0;
            let mut positions = std::collections::HashSet::new();
            // Run right, hopping, into the first enemy (on screen ~1.5-3 s in).
            while system.frame < start + 200 {
                let rel = system.frame - start;
                system.bus.input.buttons =
                    button::RIGHT | if rel % 120 < 10 { button::A } else { 0 };
                let pc = system.cpu.pc;
                if dispatcher.is_none()
                    && !system.cpu.halted
                    && pc == 0x602E
                    && mapped(&system, pc, 0x26)
                {
                    dispatcher = Some((system.cpu.sp, 0));
                }
                let frame = system.frame;
                let before = system.bus.graphics_trace().unwrap().current().blits.len();
                assert!(system.step().unknown_opcode.is_none());
                let after = system.bus.graphics_trace().unwrap().current().blits.len();
                if let Some((sp, blits)) = &mut dispatcher {
                    let first = if system.frame == frame { before } else { 0 };
                    *blits += after - first;
                    // Sprite position in world space (blit Y is screen X).
                    let ram = &system.bus.ram;
                    let camera_x = i32::from(u16::from_be_bytes([ram[0xF8], ram[0xF9]]));
                    let camera_y = i32::from(u16::from_be_bytes([ram[0xFA], ram[0xFB]]));
                    for blit in &system.bus.graphics_trace().unwrap().current().blits[first..after]
                    {
                        positions.insert((
                            i32::from(blit.destination_y) + camera_x,
                            i32::from(blit.destination_x) + camera_y,
                        ));
                    }
                    if system.cpu.sp > *sp {
                        calls += usize::from(*blits > 0);
                        dispatcher = None;
                    }
                }
            }
            drawing_calls.push(calls);
            world_positions.push(positions.len());
        }
        println!(
            "dispatcher passes that drew: {drawing_calls:?}, distinct enemy world positions: {world_positions:?}"
        );
        assert!(drawing_calls[0] > 0, "no enemy reached");
        assert!(
            drawing_calls[1] >= drawing_calls[0] * 3,
            "enemies are not drawn on extra renders: {drawing_calls:?}"
        );
        assert!(
            world_positions[1] >= world_positions[0] * 2,
            "enemies only move on native ticks: {world_positions:?}"
        );
    }

    /// The game's own spin dash (Down+A, `$DF` 09) launches a little faster
    /// under high refresh, and the death arc (`$DF` 0D, its own step/flip
    /// loop) keeps the native pace and length but moves on every vblank.
    #[test]
    fn high_refresh_spin_dash_boost_and_death_pace() {
        let Some((bios, original)) = sonic_rom_fixture() else {
            return;
        };
        let physics = gc_core::patches::find("sonic-jam/physics").unwrap();
        let refresh = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let reference = original.clone().with_patches(&[physics]).unwrap();
        let fast = original.clone().with_patches(&[physics, refresh]).unwrap();
        for dma in [false, true] {
            let snapshot = boot(bios.clone(), original.clone(), scene_options(dma))
                .unwrap()
                .save_state();
            let mut launches = Vec::new();
            let mut death_steps = Vec::new();
            let mut death_moves = Vec::new();
            let mut death_lengths = Vec::new();
            for (cart, speed) in [(&reference, 200), (&fast, 800)] {
                let run = |script: &dyn Fn(u64) -> u16, vblanks: u64| {
                    let mut system = System::new(bios.clone());
                    system.set_dma_timing(dma);
                    system.insert_cart(0, cart.clone());
                    system.load_state(&snapshot).unwrap();
                    system.set_overclock(speed);
                    let mut samples = Vec::new();
                    for vblank in 0..vblanks {
                        system.bus.input.buttons = script(vblank);
                        assert_eq!(system.run_frame(), StopReason::Done);
                        let ram = &system.bus.ram;
                        samples.push((ram[0xDF], ram[0xE1], ram[0xE4], ram[0xE9]));
                    }
                    samples
                };
                // Crouch, charge with A, release.
                let spin = run(
                    &|v| match v {
                        0..10 => button::DOWN,
                        10..13 => button::DOWN | button::A,
                        13..30 => button::DOWN,
                        _ => 0,
                    },
                    40,
                );
                launches.push(
                    spin.iter()
                        .find(|(df, ..)| *df == 0x09)
                        .map(|&(_, e1, ..)| e1 & 0x1F)
                        .expect("spin dash did not launch"),
                );
                // Run into the first enemy without rings. Only the timed-DMA
                // opening meets it in a way that kills Sonic.
                if !dma {
                    continue;
                }
                let death = run(&|_| button::RIGHT, 200);
                let start = death
                    .iter()
                    .position(|(df, ..)| *df == 0x0D)
                    .expect("Sonic did not die");
                let window = &death[start..(start + 50).min(death.len())];
                death_steps.push(window.windows(2).filter(|w| w[0].2 != w[1].2).count());
                death_moves.push(window.windows(2).filter(|w| w[0].3 != w[1].3).count());
                // The fall ends at `$E9` >= 0xBA.
                death_lengths.push(
                    window
                        .iter()
                        .position(|sample| sample.2 != 0 && sample.3 >= 0xBA)
                        .expect("death arc did not finish"),
                );
            }
            println!(
                "timed DMA={dma}: spin launch speed {launches:?}, death arc steps {death_steps:?}, moves {death_moves:?}, length {death_lengths:?} vblanks"
            );
            assert_eq!(launches[0], 20);
            assert_eq!(launches[1], 24);
            if dma {
                assert!(
                    death_steps[0] > 0 && death_steps[1] <= death_steps[0] + 1,
                    "death sequence runs fast: {death_steps:?}"
                );
                assert!(
                    death_lengths[1].abs_diff(death_lengths[0]) <= 2,
                    "death arc length changed: {death_lengths:?}"
                );
                assert!(
                    death_moves[1] >= death_moves[0] * 3,
                    "death arc is not smooth: {death_moves:?}"
                );
            }
        }
    }

    /// A jump pressed on an extra render (between native ticks) must still
    /// be taken over by the movement model; otherwise the floor snap cancels
    /// it, the ROM's own arc runs, and a slow run loses its speed.
    #[test]
    fn high_refresh_slow_jump_keeps_momentum_at_any_phase() {
        let Some((bios, original)) = sonic_rom_fixture() else {
            return;
        };
        let physics = gc_core::patches::find("sonic-jam/physics").unwrap();
        let refresh = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let reference = original.clone().with_patches(&[physics]).unwrap();
        let fast = original.clone().with_patches(&[physics, refresh]).unwrap();
        for dma in [false, true] {
            let snapshot = boot(bios.clone(), original.clone(), scene_options(dma))
                .unwrap()
                .save_state();
            // Six consecutive press times cover every phase of the five-vblank
            // native tick.
            for jump_at in 12..18u64 {
                let mut results = Vec::new();
                for (cart, speed) in [(&reference, 200), (&fast, 800)] {
                    let mut system = System::new(bios.clone());
                    system.set_dma_timing(dma);
                    system.insert_cart(0, cart.clone());
                    system.load_state(&snapshot).unwrap();
                    system.set_overclock(speed);
                    let mut airborne = false;
                    let mut slowest_in_air = i32::MAX;
                    let mut landed_at = None;
                    let mut after_landing = None;
                    for vblank in 0..150u64 {
                        // Stand still, walk briefly so Sonic is slow, jump,
                        // and keep holding Right.
                        system.bus.input.buttons = if vblank < 4 {
                            0
                        } else if (jump_at..jump_at + 10).contains(&vblank) {
                            button::RIGHT | button::A
                        } else {
                            button::RIGHT
                        };
                        assert_eq!(system.run_frame(), StopReason::Done);
                        let ram = &system.bus.ram;
                        let speed = i32::from(ram[0xE1] & 0x1F);
                        if ram[0xEC] & 0x08 != 0 {
                            airborne = true;
                            if ram[0xDF] == 0x08 {
                                slowest_in_air = slowest_in_air.min(speed);
                            }
                        } else if airborne {
                            let landed = *landed_at.get_or_insert(vblank);
                            if vblank == landed + 10 {
                                after_landing = Some(speed);
                                break;
                            }
                        }
                    }
                    results.push((slowest_in_air, after_landing.expect("jump did not land")));
                }
                println!(
                    "timed DMA={dma}, jump at {jump_at}: (slowest in air, speed after landing) {results:?}"
                );
                let ((_, reference_after), (fast_slowest, fast_after)) = (results[0], results[1]);
                assert!(
                    fast_slowest > 0,
                    "air speed dropped to 0 (timed DMA={dma}, jump at {jump_at}): {results:?}"
                );
                assert!(
                    fast_after + 1 >= reference_after,
                    "slow jump lost momentum (timed DMA={dma}, jump at {jump_at}): {results:?}"
                );
            }
        }
    }

    /// Landing with the d-pad released must not apply the ROM's per-loop
    /// friction once per render.
    #[test]
    fn high_refresh_landing_keeps_released_momentum() {
        let Some((bios, original)) = sonic_rom_fixture() else {
            return;
        };
        let physics = gc_core::patches::find("sonic-jam/physics").unwrap();
        let refresh = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let reference = original.clone().with_patches(&[physics]).unwrap();
        let fast = original.clone().with_patches(&[physics, refresh]).unwrap();
        for dma in [false, true] {
            let snapshot = boot(bios.clone(), original.clone(), scene_options(dma))
                .unwrap()
                .save_state();
            let mut losses = Vec::new();
            for (cart, speed) in [(&reference, 200), (&fast, 800)] {
                let mut system = System::new(bios.clone());
                system.set_dma_timing(dma);
                system.insert_cart(0, cart.clone());
                system.load_state(&snapshot).unwrap();
                system.set_overclock(speed);
                let mut airborne_speed = None;
                let mut landed_at = None;
                let mut loss = None;
                for vblank in 0..200u64 {
                    system.bus.input.buttons = match vblank {
                        0..60 => button::RIGHT,
                        60..70 => button::RIGHT | button::A,
                        _ => 0,
                    };
                    assert_eq!(system.run_frame(), StopReason::Done);
                    let ram = &system.bus.ram;
                    let speed = i32::from(ram[0xE1] & 0x1F);
                    if ram[0xEC] & 0x08 != 0 {
                        airborne_speed = Some(speed);
                    } else if let Some(before) = airborne_speed {
                        let landed = *landed_at.get_or_insert(vblank);
                        if vblank == landed + 10 {
                            loss = Some(before - speed);
                            break;
                        }
                    }
                }
                losses.push(loss.expect("jump did not land"));
            }
            println!("timed DMA={dma}: speed lost 10 vblanks after landing {losses:?}");
            assert!(
                losses[1] <= losses[0] + 1,
                "landing bled momentum (timed DMA={dma}): {losses:?}"
            );
        }
    }

    #[test]
    fn high_refresh_raises_rom_spring_launches() {
        let Some((bios, original)) = sonic_rom_fixture() else {
            return;
        };
        let physics = gc_core::patches::find("sonic-jam/physics").unwrap();
        let refresh = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let reference = original.clone().with_patches(&[physics]).unwrap();
        let fast = original.clone().with_patches(&[physics, refresh]).unwrap();
        for dma in [false, true] {
            let snapshot = boot(bios.clone(), original.clone(), scene_options(dma))
                .unwrap()
                .save_state();
            for spring in [0, 3] {
                let mut runs = Vec::new();
                for (cart, speed) in [(&reference, 200), (&fast, 800)] {
                    let mut system = System::new(bios.clone());
                    system.set_dma_timing(dma);
                    system.insert_cart(0, cart.clone());
                    system.load_state(&snapshot).unwrap();
                    system.set_overclock(speed);
                    system.bus.input.buttons = 0;
                    find_entry(&mut system, 0x29, 0x6724).unwrap();
                    // Enter the real ROM spring callback using the player
                    // update's return stack, not a synthetic velocity.
                    system.bus.ram[0x023F] = spring;
                    system.cpu.pc = 0x7440;
                    run_until(
                        &mut system,
                        |s| s.cpu.pc == 0x7420 && mapped(s, 0x7420, 0x29),
                        "spring impulse",
                    )
                    .unwrap();
                    assert_eq!(system.bus.ram[0xDF], 0x12);
                    // High refresh boosts the ROM velocity by 10%
                    // (`SPRING_LAUNCH_BOOST`): -30 -> -33, -58 -> -63.
                    let launch = match (spring, speed) {
                        (3, 800) => 0xDF,
                        (3, _) => 0xE2,
                        (_, 800) => 0xC1,
                        _ => 0xC6,
                    };
                    assert_eq!(system.bus.ram[0xE4], launch);
                    let mut sample = player_sample(&system);
                    let start_y = sample.y;
                    let mut rise = 0;
                    let mut landing = None;
                    let mut replay = None;
                    let mut replay_sample = sample;
                    for frame in 1u64..=180 {
                        advance_sampled_frame(&mut system, &mut sample);
                        rise = rise.max(start_y.saturating_sub(sample.y));
                        if frame > 5 && !sample.airborne && landing.is_none() {
                            landing = Some((frame, sample.y));
                        }
                        if frame == 20 {
                            let mut restored = System::new(bios.clone());
                            restored.set_dma_timing(dma);
                            restored.insert_cart(0, cart.clone());
                            restored.load_state(&system.save_state()).unwrap();
                            restored.set_overclock(speed);
                            replay = Some(restored);
                            replay_sample = sample;
                        } else if let Some(restored) = replay.as_mut() {
                            advance_sampled_frame(restored, &mut replay_sample);
                            assert_eq!(
                                (sample.x, sample.y, sample.airborne),
                                (replay_sample.x, replay_sample.y, replay_sample.airborne)
                            );
                        }
                    }
                    assert_eq!(system.bus.ram[0xE4], replay.unwrap().bus.ram[0xE4]);
                    println!(
                        "timed DMA={dma}, spring={spring}, CPU={speed}%: rise {rise}, landing {landing:?}"
                    );
                    assert!(landing.is_some(), "spring never landed");
                    runs.push((rise, landing.unwrap()));
                }
                assert!(runs[0].0 > 100, "ROM callback did not launch Sonic");
                // Height scales with the square of the boosted speed (about
                // 1.21x); arc time scales with the speed (about 1.1x).
                assert!(
                    runs[1].0 * 100 >= runs[0].0 * 115 && runs[1].0 * 100 <= runs[0].0 * 130,
                    "spring launch height not raised as expected: {runs:?}"
                );
                assert!(
                    runs[1].1.0 * 100 >= runs[0].1.0 * 100
                        && runs[1].1.0 * 100 <= runs[0].1.0 * 120,
                    "spring arc duration not raised as expected: {runs:?}"
                );
                assert_eq!(
                    runs[0].1.1, runs[1].1.1,
                    "spring landed on a different floor"
                );
            }
        }
    }

    #[derive(Clone, Copy)]
    struct PlayerSample {
        x: u16,
        y: u16,
        airborne: bool,
        speed: u8,
    }

    fn player_sample(system: &System) -> PlayerSample {
        let ram = &system.bus.ram;
        PlayerSample {
            x: u16::from_be_bytes([ram[0xFC], ram[0xFD]]),
            y: u16::from_be_bytes([ram[0xFE], ram[0xFF]]),
            airborne: ram[0xEC] & 0x08 != 0,
            speed: ram[0xE1] & 0x1F,
        }
    }

    // Collision/draw passes temporarily offset the player coordinates. Sample
    // after they have been restored, immediately before the page flip.
    fn advance_sampled_frame(system: &mut System, sample: &mut PlayerSample) {
        let until = system.frame + 1;
        while system.frame < until {
            if system.cpu.pc == 0x55BD && mapped(system, 0x55BD, 0x20) && !system.cpu.halted {
                *sample = player_sample(system);
            }
            let info = system.step();
            assert!(
                info.unknown_opcode.is_none(),
                "unknown opcode at {:04X}",
                system.cpu.last_pc
            );
        }
    }

    #[test]
    fn pixel_differences_count_each_two_bit_pixel() {
        assert_eq!(changed_pixels(&[0x00, 0xFF], &[0x00, 0xFF]), 0);
        assert_eq!(changed_pixels(&[0x00], &[0x1B]), 3);
        assert_eq!(changed_pixels(&[0x00], &[0xFF]), 4);
    }

    #[test]
    fn isolated_replay_matches_sonic_drawing() {
        let dir = std::env::var_os("GC_ROM_DIR").map_or_else(
            || {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .ancestors()
                    .nth(3)
                    .expect("gc-core must be in the emulator workspace")
                    .join("Roms")
            },
            PathBuf::from,
        );
        if !dir.is_dir() {
            eprintln!("skipping Sonic renderer probe: ROM directory missing");
            return;
        }
        let bios = match Bios::find_in_dir(&dir) {
            Ok(bios) => bios,
            Err(gc_core::bios::BiosError::NotFound { .. }) => {
                eprintln!("skipping Sonic renderer probe: BIOS missing");
                return;
            }
            Err(error) => panic!("failed to load BIOS: {error}"),
        };
        assert!(bios.info().internal_known() && bios.info().kernel_known());
        let path = dir.join("Sonic Jam (1998) (71-734).tgc");
        if !path.is_file() {
            eprintln!("skipping Sonic renderer probe: cartridge missing");
            return;
        }
        let original = Cart::load(&path).expect("load Sonic");
        assert_eq!(
            (original.original_crc, original.file_size),
            (SONIC_CRC, SONIC_SIZE)
        );

        for (entry_bank, entry_pc) in [
            (0x20, 0x4C64),
            (0x24, 0x601E),
            (0x24, 0x67D6),
            (0x20, 0x4FBD),
            (0x25, 0x603A),
        ] {
            let configurations: &[(bool, bool)] = if (entry_bank, entry_pc) == (0x20, 0x4C64)
                || (entry_bank, entry_pc) == (0x24, 0x601E)
            {
                &[(false, false), (true, false), (true, true)]
            } else {
                &[(true, false)]
            };
            for &(dma_timing, physics) in configurations {
                let options = Options {
                    dma_timing,
                    physics,
                    high_refresh: false,
                    rate_check_frames: None,
                    samples: 1,
                    entry_bank,
                    entry_pc,
                };
                let cart = if physics {
                    original
                        .clone()
                        .with_patches(&[gc_core::patches::find("sonic-jam/physics").unwrap()])
                        .unwrap()
                } else {
                    original.clone()
                };
                let mut live = boot(bios.clone(), cart.clone(), options).unwrap();
                find_entry(&mut live, entry_bank, entry_pc).unwrap();
                let snapshot = live.save_state();
                let original_vram = live.bus.vram.clone();
                let (mut same, same_run) = replay(
                    &bios,
                    &cart,
                    &snapshot,
                    options,
                    live.overclock(),
                    entry_bank,
                    entry_pc,
                )
                .unwrap();
                assert_eq!(
                    live.save_state(),
                    snapshot,
                    "sandbox changed the live machine"
                );
                let reference = run_routine(&mut live).unwrap();
                assert!(reference.blits > 0);
                let expected_blits = match (entry_bank, entry_pc) {
                    (0x20, 0x4C64) | (0x24, 0x601E) => 130,
                    (0x24, 0x67D6) => 38,
                    (0x20, 0x4FBD) => 6,
                    (0x25, 0x603A) => 2,
                    _ => unreachable!("test routine has no expected blit count"),
                };
                assert_eq!(
                    reference.blits, expected_blits,
                    "unexpected blit count at {entry_bank:02X}:{entry_pc:04X}"
                );
                assert_eq!(same_run.blits, reference.blits);
                assert_ne!(live.bus.vram, original_vram, "routine did not draw");
                assert_eq!(same.bus.vram, live.bus.vram);
                if !physics {
                    assert_eq!(same.save_state(), live.save_state());
                }
                let mut fast_replays = Vec::new();
                for speed in [200, 400, 800] {
                    let (fast, run) = replay(
                        &bios, &cart, &snapshot, options, speed, entry_bank, entry_pc,
                    )
                    .unwrap();
                    assert_eq!(run.blits, reference.blits);
                    assert_eq!(
                        fast.bus.vram, live.bus.vram,
                        "VRAM differs at {speed}% with dma={dma_timing}, physics={physics}"
                    );
                    fast_replays.push((speed, fast, run.cycles));
                }
                let live_tail = run_to_flip(&mut live).unwrap();
                let same_tail = run_to_flip(&mut same).unwrap();
                assert!(reference.blits + live_tail.blits > 0);
                assert_eq!(same_tail.blits, live_tail.blits);
                assert_eq!(same.bus.vram, live.bus.vram);
                for (speed, mut fast, draw_cycles) in fast_replays {
                    let tail = run_to_flip(&mut fast).unwrap();
                    assert_eq!(tail.blits, live_tail.blits);
                    assert_eq!(
                        fast.bus.vram, live.bus.vram,
                        "VRAM differs at the flip at {speed}% with dma={dma_timing}, physics={physics}"
                    );
                    if (entry_bank, entry_pc) == (0x20, 0x4C64)
                        && dma_timing
                        && !physics
                        && speed == 800
                    {
                        let interval =
                            gc_core::system::CPU_HZ * 1_000_000 / gc_core::system::REFRESH_UHZ;
                        let cycles = draw_cycles + tail.cycles;
                        assert!(
                            cycles < interval,
                            "sampled 8x replay exceeds one refresh interval: {cycles} >= {interval}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn high_refresh_substeps_match_paced_player_travel() {
        let dir = std::env::var_os("GC_ROM_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .ancestors()
                    .nth(3)
                    .expect("gc-core must be in the emulator workspace")
                    .join("Roms")
            });
        if !dir.is_dir() {
            eprintln!("skipping Sonic high-refresh check: ROM directory missing");
            return;
        }
        let bios = match Bios::find_in_dir(&dir) {
            Ok(bios) => bios,
            Err(gc_core::bios::BiosError::NotFound { .. }) => {
                eprintln!("skipping Sonic high-refresh check: BIOS missing");
                return;
            }
            Err(error) => panic!("failed to load BIOS: {error}"),
        };
        let path = dir.join("Sonic Jam (1998) (71-734).tgc");
        if !path.is_file() {
            eprintln!("skipping Sonic high-refresh check: cartridge missing");
            return;
        }
        let original = Cart::load(&path).expect("load Sonic");
        let physics = gc_core::patches::find("sonic-jam/physics").unwrap();
        let high_refresh = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let physics_cart = original.clone().with_patches(&[physics]).unwrap();
        let cart = original
            .clone()
            .with_patches(&[physics, high_refresh])
            .unwrap();
        let options = Options {
            dma_timing: false,
            physics: false,
            high_refresh: true,
            rate_check_frames: Some(60),
            samples: 1,
            entry_bank: DEFAULT_ENTRY_BANK,
            entry_pc: DEFAULT_ENTRY_PC,
        };
        let initial = boot(bios.clone(), original, options).unwrap();
        let snapshot = initial.save_state();
        let stock = run_rate_check(&bios, &physics_cart, &snapshot, options, 200, 60).unwrap();
        let fast = run_rate_check(&bios, &cart, &snapshot, options, 800, 60).unwrap();
        let stock_distance = stock.end_position.wrapping_sub(stock.start_position);
        let fast_distance = fast.end_position.wrapping_sub(fast.start_position);
        assert!(
            fast.flips >= stock.flips * 5,
            "{} vs {}",
            fast.flips,
            stock.flips
        );
        assert!(
            stock_distance.abs_diff(fast_distance) <= 5,
            "player travel differs: stock {stock_distance}, 8x {fast_distance}"
        );
        assert_eq!(stock.after[2], fast.after[2]);
    }

    fn sonic_rom_fixture() -> Option<(Bios, Cart)> {
        let dir = std::env::var_os("GC_ROM_DIR").map_or_else(
            || {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .ancestors()
                    .nth(3)
                    .expect("gc-core must be in the emulator workspace")
                    .join("Roms")
            },
            PathBuf::from,
        );
        if !dir.is_dir() {
            eprintln!("skipping Sonic patch coexistence check: ROM directory missing");
            return None;
        }
        let bios = match Bios::find_in_dir(&dir) {
            Ok(bios) => bios,
            Err(gc_core::bios::BiosError::NotFound { .. }) => {
                eprintln!("skipping Sonic patch coexistence check: BIOS missing");
                return None;
            }
            Err(error) => panic!("failed to load BIOS: {error}"),
        };
        assert!(bios.info().internal_known() && bios.info().kernel_known());
        let path = dir.join("Sonic Jam (1998) (71-734).tgc");
        if !path.is_file() {
            eprintln!("skipping Sonic patch coexistence check: cartridge missing");
            return None;
        }
        let original = Cart::load(&path).expect("load Sonic");
        assert_eq!(
            (original.original_crc, original.file_size),
            (SONIC_CRC, SONIC_SIZE)
        );
        Some((bios, original))
    }

    #[test]
    fn high_refresh_and_physics_coexist_during_movement_and_jump() {
        let Some((bios, original)) = sonic_rom_fixture() else {
            return;
        };
        let physics = gc_core::patches::find("sonic-jam/physics").unwrap();
        let high_refresh = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let high_only = original.clone().with_patches(&[high_refresh]).unwrap();
        let combined = original
            .clone()
            .with_patches(&[physics, high_refresh])
            .unwrap();
        let reversed = original
            .clone()
            .with_patches(&[high_refresh, physics])
            .unwrap();
        let physics_only = original.clone().with_patches(&[physics]).unwrap();

        for dma_timing in [false, true] {
            let options = Options {
                dma_timing,
                physics: false,
                high_refresh: false,
                rate_check_frames: None,
                samples: 1,
                entry_bank: DEFAULT_ENTRY_BANK,
                entry_pc: DEFAULT_ENTRY_PC,
            };
            let snapshot = boot(bios.clone(), original.clone(), options)
                .unwrap()
                .save_state();
            let mut systems: Vec<_> = [&high_only, &combined, &reversed]
                .into_iter()
                .map(|cart| {
                    let mut system = System::new(bios.clone());
                    system.set_dma_timing(dma_timing);
                    system.insert_cart(0, cart.clone());
                    system.load_state(&snapshot).unwrap();
                    system.set_overclock(800);
                    system
                })
                .collect();
            let mut reference = System::new(bios.clone());
            reference.set_dma_timing(dma_timing);
            reference.insert_cart(0, physics_only.clone());
            reference.load_state(&snapshot).unwrap();
            reference.set_overclock(200);
            let mut samples = [player_sample(&systems[0]); 3];
            let mut reference_sample = player_sample(&reference);
            let mut restored_sample = samples[0];
            let mut reference_airborne = false;
            let mut reference_landing_y = None;
            let mut reference_rise = 0i16;
            let start_x = u16::from_be_bytes([systems[0].bus.ram[0xFC], systems[0].bus.ram[0xFD]]);
            let start_y = u16::from_be_bytes([systems[0].bus.ram[0xFE], systems[0].bus.ram[0xFF]]);
            let mut max_rise = 0i16;
            let mut airborne = false;
            let mut landed = false;
            let mut air_release_x = None;
            let mut air_end_x = None;
            let mut landing_y = None;
            let mut restored: Option<System> = None;
            for frame in 0..180 {
                let buttons = if frame < 60 {
                    button::RIGHT
                } else if frame < 70 {
                    button::RIGHT | button::A
                } else if frame < 90 {
                    button::A
                } else {
                    0
                };
                for (system, sample) in systems.iter_mut().zip(&mut samples) {
                    system.bus.input.buttons = buttons;
                    advance_sampled_frame(system, sample);
                }
                reference.bus.input.buttons = buttons;
                advance_sampled_frame(&mut reference, &mut reference_sample);
                let reference_y = reference_sample.y;
                reference_rise = reference_rise.max(start_y.wrapping_sub(reference_y) as i16);
                if frame >= 60 && reference_sample.airborne {
                    reference_airborne = true;
                } else if reference_airborne && reference_landing_y.is_none() {
                    reference_landing_y = Some(reference_y);
                }
                if let Some(restored) = &mut restored {
                    restored.bus.input.buttons = buttons;
                    advance_sampled_frame(restored, &mut restored_sample);
                    for (expected, actual) in [
                        (samples[0].x, restored_sample.x),
                        (samples[0].y, restored_sample.y),
                    ] {
                        assert!(
                            (expected.wrapping_sub(actual) as i16).unsigned_abs() <= 1,
                            "save/load changed position at frame {frame}, timed DMA={dma_timing}: {expected} vs {actual}"
                        );
                    }
                    assert_eq!(
                        restored_sample.airborne, samples[0].airborne,
                        "save/load changed airborne state at frame {frame}, timed DMA={dma_timing}"
                    );
                }
                for system in &systems[1..] {
                    assert_eq!(
                        system.save_state(),
                        systems[0].save_state(),
                        "patch selection/order changed behavior at frame {frame}, timed DMA={dma_timing}"
                    );
                }
                let sample = samples[0];
                let x = sample.x;
                let y = sample.y;
                max_rise = max_rise.max(start_y.wrapping_sub(y) as i16);
                if frame >= 60 && sample.airborne {
                    airborne = true;
                } else if airborne && !landed {
                    landed = true;
                    landing_y = Some(y);
                }
                if frame == 69 {
                    assert!(sample.airborne, "Sonic was not airborne on release");
                    air_release_x = Some(x);
                } else if frame == 89 {
                    assert!(sample.airborne, "Sonic landed before the momentum check");
                    air_end_x = Some(x);
                }
                if frame == 75 {
                    assert!(sample.airborne, "save point was not airborne");
                    let state = systems[0].save_state();
                    let mut loaded = System::new(bios.clone());
                    loaded.set_dma_timing(dma_timing);
                    loaded.set_overclock(800);
                    loaded.insert_cart(0, combined.clone());
                    loaded.load_state(&state).unwrap();
                    assert_eq!(loaded.save_state(), state);
                    restored_sample = sample;
                    restored = Some(loaded);
                }
            }
            let end_x = samples[0].x;
            println!(
                "timed DMA={dma_timing}: x {start_x}->{end_x}, rise {max_rise}, airborne={airborne}, landed={landed}, released momentum {air_release_x:?}->{air_end_x:?}"
            );
            println!(
                "reference physics: x {}, rise {reference_rise}, start y {start_y}, landing {reference_landing_y:?}; high-refresh landing {landing_y:?}",
                reference_sample.x
            );
            assert!(end_x > start_x, "Right did not move Sonic");
            assert!(airborne, "jump did not enter the airborne state");
            assert!(
                (60..=90).contains(&max_rise),
                "unexpected jump height: {max_rise}"
            );
            assert!(landed, "Sonic did not land");
            let landing_delta = landing_y.unwrap().wrapping_sub(start_y) as i16;
            assert!(
                (-8..=8).contains(&landing_delta),
                "landing did not return to the same floor: {landing_delta}"
            );
            assert!(
                air_end_x.unwrap() > air_release_x.unwrap(),
                "air momentum was lost after releasing Right"
            );

            let high = run_rate_check(&bios, &combined, &snapshot, options, 800, 60).unwrap();
            let paced = run_rate_check(&bios, &physics_only, &snapshot, options, 800, 60).unwrap();
            let paced_2x =
                run_rate_check(&bios, &physics_only, &snapshot, options, 200, 60).unwrap();
            println!(
                "timed DMA={dma_timing}: combined 8x {} flips/{} px, physics-only 8x {} flips/{} px, physics-only 2x {} flips/{} px",
                high.flips,
                high.end_position.wrapping_sub(high.start_position),
                paced.flips,
                paced.end_position.wrapping_sub(paced.start_position),
                paced_2x.flips,
                paced_2x.end_position.wrapping_sub(paced_2x.start_position)
            );
            assert!(
                high.flips > paced.flips * 3,
                "combined patch did not remove physics pacing: {} vs {} flips",
                high.flips,
                paced.flips
            );
        }
    }

    #[test]
    fn high_refresh_animation_and_ground_controls_follow_machine_time() {
        let Some((bios, original)) = sonic_rom_fixture() else {
            return;
        };
        let physics = gc_core::patches::find("sonic-jam/physics").unwrap();
        let high_refresh = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let physics_cart = original.clone().with_patches(&[physics]).unwrap();
        let high_cart = original
            .clone()
            .with_patches(&[physics, high_refresh])
            .unwrap();
        for dma_timing in [false, true] {
            let options = Options {
                dma_timing,
                physics: false,
                high_refresh: false,
                rate_check_frames: None,
                samples: 1,
                entry_bank: DEFAULT_ENTRY_BANK,
                entry_pc: DEFAULT_ENTRY_PC,
            };
            let snapshot = boot(bios.clone(), original.clone(), options)
                .unwrap()
                .save_state();
            let reference =
                run_rate_check(&bios, &physics_cart, &snapshot, options, 200, 60).unwrap();
            let fast = run_rate_check(&bios, &high_cart, &snapshot, options, 800, 60).unwrap();
            let long = run_rate_check(&bios, &high_cart, &snapshot, options, 800, 300).unwrap();
            assert!(
                fast.animation_ticks <= 13,
                "animation tick rate exceeded native time"
            );
            assert!(
                long.animation_ticks <= 61,
                "long-run animation tick rate exceeded native time"
            );
            println!(
                "timed DMA={dma_timing}: 300-vblank high-refresh run: {} animation ticks, {} flips, {} px",
                long.animation_ticks,
                long.flips,
                long.end_position.wrapping_sub(long.start_position)
            );
            let distance =
                |result: &RateCheck| result.end_position.wrapping_sub(result.start_position);
            println!(
                "timed DMA={dma_timing}: physics {} px/{} animation changes, high-refresh {} px/{} animation changes",
                distance(&reference),
                reference.animation_changes,
                distance(&fast),
                fast.animation_changes
            );
            let mut stops: Vec<(u64, u16)> = Vec::new();
            for (cart, speed) in [(&physics_cart, 200), (&high_cart, 800)] {
                let mut system = System::new(bios.clone());
                system.set_dma_timing(dma_timing);
                system.insert_cart(0, cart.clone());
                system.load_state(&snapshot).unwrap();
                system.set_overclock(speed);
                let mut sample = player_sample(&system);
                system.bus.input.buttons = button::RIGHT;
                for _ in 0..60 {
                    advance_sampled_frame(&mut system, &mut sample);
                }
                let release_x = sample.x;
                let running_state = system.save_state();
                let running_sample = sample;
                system.bus.input.buttons = 0;
                let mut stopped_at = None;
                let mut last_x = release_x;
                let mut still_frames = 0;
                for frame in 1..=120 {
                    advance_sampled_frame(&mut system, &mut sample);
                    let x = sample.x;
                    if x == last_x && sample.speed == 0 {
                        still_frames += 1;
                        if still_frames == 10 && stopped_at.is_none() {
                            stopped_at = Some(frame - 9);
                        }
                    } else {
                        still_frames = 0;
                    }
                    last_x = x;
                }
                assert!(
                    stopped_at.is_some(),
                    "Sonic did not stop after release at {speed}%"
                );
                stops.push((stopped_at.unwrap(), sample.x.wrapping_sub(release_x)));
                println!(
                    "timed DMA={dma_timing}, CPU={speed}%: stopped after {} vblanks, {} px",
                    stops.last().unwrap().0,
                    stops.last().unwrap().1
                );
                system.load_state(&running_state).unwrap();
                sample = running_sample;
                system.bus.input.buttons = button::LEFT;
                let mut forward_drift = 0;
                for _ in 0..60 {
                    advance_sampled_frame(&mut system, &mut sample);
                    forward_drift = forward_drift.max(sample.x.wrapping_sub(release_x) as i16);
                }
                assert!(
                    sample.x < release_x,
                    "Left did not reverse movement at {speed}%"
                );
                assert!(
                    forward_drift <= 12,
                    "reversal kept sliding forward: {forward_drift} px at {speed}%"
                );
            }
            assert!(
                stops[0].0.abs_diff(stops[1].0) <= 10,
                "high-refresh caused excessive coasting time: {stops:?}"
            );
            assert!(
                stops[0].1.abs_diff(stops[1].1) <= 5,
                "high-refresh caused excessive stopping distance: {stops:?}"
            );
            assert!(
                reference.animation_changes.abs_diff(fast.animation_changes) <= 3,
                "animation cadence accelerated: {} vs {}",
                reference.animation_changes,
                fast.animation_changes
            );
            assert!(
                distance(&reference).abs_diff(distance(&fast)) <= 5,
                "acceleration differs across DMA/CPU timing: {} vs {} px",
                distance(&reference),
                distance(&fast)
            );
        }
    }
}
