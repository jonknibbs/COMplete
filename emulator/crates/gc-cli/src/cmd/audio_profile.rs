//! `audio-profile`: sound-register write statistics while running a cart.

use std::collections::BTreeMap;
use std::path::PathBuf;

use gc_core::{Cart, System, regs};

use crate::args::{AnyResult, Press, StateArgs, Tap, parse_press, parse_tap};
use crate::harness::{apply_input, finish_state, start_system};

#[derive(clap::Args)]
pub struct AudioProfileArgs {
    /// Not with --fixture, which supplies the cart.
    #[arg(long, required_unless_present = "fixture")]
    pub cart: Option<PathBuf>,
    /// Number of frames to profile, counted from the start (or --load-state).
    #[arg(long, default_value_t = 2000)]
    pub frames: u64,
    /// Begin counting at this frame, while still running from the start.
    #[arg(long, default_value_t = 0)]
    pub from_frame: u64,
    /// Scripted input `FRAME:BUTTON[:FRAMES[:EVERY:COUNT]]` (repeatable), e.g.
    /// `1200:a:5`; with EVERY:COUNT the press repeats COUNT times, EVERY
    /// frames apart (`0:d:4:20:100` taps D every 20 frames, 100 times).
    #[arg(long, value_parser = parse_press)]
    pub press: Vec<Press>,
    /// Scripted stylus tap `FRAME:X:Y[:FRAMES]` (repeatable).
    #[arg(long, value_parser = parse_tap)]
    pub tap: Vec<Tap>,
    #[command(flatten)]
    pub state: StateArgs,
}

pub fn run(roms: &Option<PathBuf>, args: AudioProfileArgs) -> AnyResult<()> {
    let AudioProfileArgs {
        cart,
        frames,
        from_frame,
        press,
        tap,
        state,
    } = args;
    if from_frame >= frames {
        return Err("--from-frame must be less than --frames".into());
    }
    let (mut sys, start) = start_system(roms, &cart, &state)?;
    sys.set_write_watches(vec![(regs::SGC, regs::SGDA), (regs::SG0W0, regs::SG1W0 + 15)]);
    sys.set_write_log(true);
    let mut profile = AudioProfile::default();
    while sys.frame() - start < frames {
        apply_input(&mut sys, start, &press, &tap);
        let _ = sys.take_watch_hit();
        let cycles_before = sys.cycles();
        sys.step();
        let elapsed = sys.cycles() - cycles_before;
        let measuring = sys.frame() - start >= from_frame;
        let hits = sys.take_write_log();
        if measuring {
            profile.observe_state(elapsed, sys.bus().ram());
            for hit in hits {
                let (source, source_offset) = mapped_memory_location(&sys, sys.cpu().last_pc);
                let (data_source, data_offset) = mapped_memory_location(&sys, sys.cpu().rr(2));
                profile.observe_write(
                    AudioWrite {
                        addr: hit.addr,
                        value: hit.value,
                        cycle: cycles_before,
                        pc: sys.cpu().last_pc,
                        code_source: source,
                        code_offset: source_offset,
                        rr2_source: data_source,
                        rr2_offset: data_offset,
                    },
                    sys.bus().ram(),
                );
            }
        }
        let _ = sys.take_watch_hit();
    }
    let loaded_cart = sys.bus().carts()[0]
        .as_ref()
        .ok_or("audio-profile requires a cartridge in slot 1")?;
    profile.print(loaded_cart, frames, sys.frame() - start, from_frame);
    finish_state(&sys, &state)?;
    Ok(())
}

#[derive(Default)]
struct RegisterStats {
    writes: u64,
    min: Option<u8>,
    max: Option<u8>,
    values: [u64; 4],
}

impl RegisterStats {
    fn observe(&mut self, value: u8) {
        self.writes += 1;
        self.min = Some(self.min.map_or(value, |min| min.min(value)));
        self.max = Some(self.max.map_or(value, |max| max.max(value)));
        self.values[value as usize / 64] |= 1 << (value % 64);
    }

    fn distinct_values(&self) -> u32 {
        self.values.iter().map(|bits| bits.count_ones()).sum()
    }
}

#[derive(Default)]
struct DacWriterStats {
    writes: u64,
    source_min: Option<u32>,
    source_max: Option<u32>,
    output_min: Option<u8>,
    output_max: Option<u8>,
    output_values: [u64; 4],
    same_pointer: u64,
    next_byte_pointer: u64,
    other_pointer: u64,
    last_source_offset: Option<u32>,
}

impl DacWriterStats {
    fn observe(&mut self, source_offset: u32, value: u8) {
        self.writes += 1;
        self.source_min = Some(
            self.source_min
                .map_or(source_offset, |min| min.min(source_offset)),
        );
        self.source_max = Some(
            self.source_max
                .map_or(source_offset, |max| max.max(source_offset)),
        );
        self.output_min = Some(self.output_min.map_or(value, |min| min.min(value)));
        self.output_max = Some(self.output_max.map_or(value, |max| max.max(value)));
        self.output_values[value as usize / 64] |= 1 << (value % 64);
        if let Some(previous) = self.last_source_offset {
            if source_offset == previous {
                self.same_pointer += 1;
            } else if source_offset == previous.saturating_add(1) {
                self.next_byte_pointer += 1;
            } else {
                self.other_pointer += 1;
            }
        }
        self.last_source_offset = Some(source_offset);
    }
}

struct AudioWrite {
    addr: u16,
    value: u8,
    cycle: u64,
    pc: u16,
    code_source: String,
    code_offset: u32,
    rr2_source: String,
    rr2_offset: u32,
}

struct AudioProfile {
    registers: [RegisterStats; 0x80],
    cycles: u64,
    gate_cycles: u64,
    direct_cycles: u64,
    channel_cycles: [u64; 3],
    periods: [Option<(u16, u16)>; 3],
    attenuation: [Option<(u8, u8)>; 3],
    dac_writes: u64,
    direct_dac_writes: u64,
    dac_min: Option<u8>,
    dac_max: Option<u8>,
    dac_values: [u64; 4],
    dac_writer_locations: BTreeMap<(u16, String, u32, String), DacWriterStats>,
    /// Writes to the tone periods and to wave RAM, by mapped code location:
    /// where a game's music and sound drivers sit.
    period_writers: BTreeMap<(String, u32), u64>,
    wave_writers: BTreeMap<(String, u32), u64>,
    last_dac_cycle: Option<u64>,
    dac_interval_count: u64,
    dac_interval_total: u64,
    dac_interval_min: Option<u64>,
    dac_interval_max: Option<u64>,
    dac_intervals: Vec<u64>,
}

impl Default for AudioProfile {
    fn default() -> Self {
        Self {
            registers: std::array::from_fn(|_| RegisterStats::default()),
            cycles: 0,
            gate_cycles: 0,
            direct_cycles: 0,
            channel_cycles: [0; 3],
            periods: [None; 3],
            attenuation: [None; 3],
            dac_writes: 0,
            direct_dac_writes: 0,
            dac_min: None,
            dac_max: None,
            dac_values: [0; 4],
            dac_writer_locations: BTreeMap::new(),
            period_writers: BTreeMap::new(),
            wave_writers: BTreeMap::new(),
            last_dac_cycle: None,
            dac_interval_count: 0,
            dac_interval_total: 0,
            dac_interval_min: None,
            dac_interval_max: None,
            dac_intervals: Vec::new(),
        }
    }
}

impl AudioProfile {
    /// The code writing the tone periods and wave RAM: a game's music and
    /// sound drivers.
    fn print_driver_writers(&self) {
        for (what, writers) in [("tone period", &self.period_writers), ("wave RAM", &self.wave_writers)] {
            if writers.is_empty() {
                continue;
            }
            let mut writers: Vec<_> = writers.iter().collect();
            writers.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
            let list: Vec<_> = writers
                .iter()
                .take(5)
                .map(|((source, offset), writes)| format!("{source}+{offset:06X} ({writes})"))
                .collect();
            println!("most frequent {what} writers: {}", list.join(", "));
        }
    }

    fn observe_write(&mut self, write: AudioWrite, ram: &[u8]) {
        let AudioWrite {
            addr,
            value,
            cycle,
            pc,
            code_source,
            code_offset,
            rr2_source,
            rr2_offset,
        } = write;
        self.registers[addr as usize].observe(value);
        let writers = match addr {
            regs::SG0TH..=regs::SG1TL | regs::SG2TH | regs::SG2TL => Some(&mut self.period_writers),
            a if (regs::SG0W0..=regs::SG1W0 + 15).contains(&a) => Some(&mut self.wave_writers),
            _ => None,
        };
        if let Some(writers) = writers {
            *writers.entry((code_source.clone(), code_offset)).or_default() += 1;
        }
        if addr != regs::SGDA {
            return;
        }

        self.dac_writes += 1;
        self.dac_writer_locations
            .entry((pc, code_source, code_offset, rr2_source))
            .or_default()
            .observe(rr2_offset, value);
        self.dac_min = Some(self.dac_min.map_or(value, |min| min.min(value)));
        self.dac_max = Some(self.dac_max.map_or(value, |max| max.max(value)));
        self.dac_values[value as usize / 64] |= 1 << (value % 64);
        if ram[regs::SGC as usize] & 0x8F == 0x88 {
            self.direct_dac_writes += 1;
            if let Some(previous) = self.last_dac_cycle {
                let interval = cycle.saturating_sub(previous);
                self.dac_interval_count += 1;
                self.dac_interval_total += interval;
                self.dac_intervals.push(interval);
                self.dac_interval_min = Some(
                    self.dac_interval_min
                        .map_or(interval, |min| min.min(interval)),
                );
                self.dac_interval_max = Some(
                    self.dac_interval_max
                        .map_or(interval, |max| max.max(interval)),
                );
            }
            self.last_dac_cycle = Some(cycle);
        } else {
            self.last_dac_cycle = None;
        }
    }

    fn observe_state(&mut self, cycles: u64, ram: &[u8]) {
        self.cycles += cycles;
        let control = ram[regs::SGC as usize];
        if control & 0x80 != 0 {
            self.gate_cycles += cycles;
        } else {
            self.last_dac_cycle = None;
        }
        if control & 0x8F == 0x88 {
            self.direct_cycles += cycles;
        } else {
            self.last_dac_cycle = None;
        }
        let high_regs = [regs::SG0TH, regs::SG1TH, regs::SG2TH];
        let low_regs = [regs::SG0L, regs::SG1L, regs::SG2L];
        for channel in 0..3 {
            if control & 0x80 == 0 || control & (1 << channel) == 0 {
                continue;
            }
            let high = ram[high_regs[channel] as usize] as u16;
            let period = ((high & 15) << 8) | ram[(high_regs[channel] + 1) as usize] as u16;
            if period <= 1 {
                continue;
            }
            self.channel_cycles[channel] += cycles;
            self.periods[channel] = Some(
                self.periods[channel].map_or((period, period), |(min, max)| {
                    (min.min(period), max.max(period))
                }),
            );
            let volume = ram[low_regs[channel] as usize] & 31;
            self.attenuation[channel] = Some(
                self.attenuation[channel].map_or((volume, volume), |(min, max)| {
                    (min.min(volume), max.max(volume))
                }),
            );
        }
    }

    fn print(&self, cart: &Cart, frames: u64, actual_frames: u64, from_frame: u64) {
        println!("cartridge {}  CRC32 {:08X}", cart.title(), cart.file_crc);
        println!(
            "frames requested {frames}, completed {actual_frames}; measured frames {}..{} ({} cycles, {:.2} s)",
            from_frame,
            actual_frames,
            self.cycles,
            self.cycles as f64 / gc_core::system::CPU_HZ as f64
        );
        println!(
            "sound gate on {:.2}%  direct DAC {:.2}%",
            percent(self.gate_cycles, self.cycles),
            percent(self.direct_cycles, self.cycles)
        );
        for channel in 0..3 {
            let name = ["SG0", "SG1", "SG2"][channel];
            let active = self.channel_cycles[channel];
            if let (Some((min_period, max_period)), Some((min_volume, max_volume))) =
                (self.periods[channel], self.attenuation[channel])
            {
                println!(
                    "{name}: active {:.2}%  time constant {min_period}..{max_period}  attenuation {min_volume}..{max_volume}",
                    percent(active, self.cycles)
                );
            } else {
                println!("{name}: no valid active time-constant observed");
            }
        }
        println!(
            "SGDA writes {} ({} in direct mode), values {}..{} ({} distinct)",
            self.dac_writes,
            self.direct_dac_writes,
            self.dac_min
                .map_or_else(|| "n/a".to_owned(), |v| v.to_string()),
            self.dac_max
                .map_or_else(|| "n/a".to_owned(), |v| v.to_string()),
            self.dac_values
                .iter()
                .map(|bits| bits.count_ones())
                .sum::<u32>()
        );
        let mut writer_locations: Vec<_> = self.dac_writer_locations.iter().collect();
        writer_locations.sort_by(|(location_a, stats_a), (location_b, stats_b)| {
            stats_b
                .writes
                .cmp(&stats_a.writes)
                .then_with(|| location_a.cmp(location_b))
        });
        if !writer_locations.is_empty() {
            println!(
                "most frequent SGDA writers (PC => mapped code; rr2 => mapped address at write): {}",
                writer_locations
                    .iter()
                    .take(5)
                    .map(|((pc, source, offset, data_source), stats)| {
                        format!(
                            "{pc:04X} => {source}+{offset:06X}; rr2 {data_source}+{:06X}..{:06X} ({} writes; DAC {:02X}..{:02X}, {} values; rr2 same/+1/other {}/{}/{})",
                            stats.source_min.unwrap_or_default(),
                            stats.source_max.unwrap_or_default(),
                            stats.writes,
                            stats.output_min.unwrap_or_default(),
                            stats.output_max.unwrap_or_default(),
                            stats.output_values.iter().map(|bits| bits.count_ones()).sum::<u32>(),
                            stats.same_pointer,
                            stats.next_byte_pointer,
                            stats.other_pointer
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if let Some(mean) = self.dac_interval_total.checked_div(self.dac_interval_count) {
            let min = self.dac_interval_min.unwrap_or_default();
            let max = self.dac_interval_max.unwrap_or_default();
            let mut intervals = self.dac_intervals.clone();
            intervals.sort_unstable();
            let median = intervals[intervals.len() / 2];
            let p95 = intervals[(intervals.len() - 1) * 95 / 100];
            println!(
                "direct SGDA intervals: mean {mean} cycles, median {median} ({:.1} Hz), p95 {p95}, min {min}, max {max}",
                if median == 0 {
                    0.0
                } else {
                    gc_core::system::CPU_HZ as f64 / median as f64
                }
            );
        }
        self.print_driver_writers();
        println!("sound register writes:");
        for addr in regs::SGC..=regs::SGDA {
            print_register(self, addr);
        }
        for addr in regs::SG0W0..=(regs::SG1W0 + 15) {
            print_register(self, addr);
        }
    }
}

fn mapped_memory_location(sys: &System, addr: u16) -> (String, u32) {
    match addr {
        0x1000..=0x1FFF => ("Internal BIOS".to_owned(), (addr - 0x1000) as u32),
        0x2000..=0x9FFF => {
            let bank = sys.bus().banks()[((addr - 0x2000) / 0x2000) as usize];
            let offset = bank.offset + u32::from(addr & 0x1FFF);
            match bank.source {
                gc_core::bus::BankSource::Kernel => ("Kernel BIOS".to_owned(), offset),
                gc_core::bus::BankSource::Cart(slot) => (format!("Cart{}", slot + 1), offset),
            }
        }
        0x0000..=0x03FF => ("On-chip RAM".to_owned(), u32::from(addr)),
        0x0400..=0x0FFF => ("Unmapped".to_owned(), u32::from(addr)),
        0xA000..=0xDFFF => ("VRAM".to_owned(), u32::from(addr - 0xA000)),
        0xE000..=0xFFFF => ("Extended RAM".to_owned(), u32::from(addr - 0xE000)),
    }
}

fn percent(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 * 100.0 / whole as f64
    }
}

fn print_register(profile: &AudioProfile, addr: u16) {
    let stats = &profile.registers[addr as usize];
    if stats.writes == 0 {
        return;
    }
    if addr >= regs::SG0W0 {
        println!(
            "  {:<7} writes {:>8}  values {:>3}",
            regs::name(addr).unwrap_or(""),
            stats.writes,
            stats.distinct_values()
        );
    } else {
        println!(
            "  {:<7} writes {:>8}  values {:>3}  range {:02X}..{:02X}",
            regs::name(addr).unwrap_or(""),
            stats.writes,
            stats.distinct_values(),
            stats.min.unwrap_or_default(),
            stats.max.unwrap_or_default()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_profile_counts_register_values_and_direct_dac_intervals() {
        let mut profile = AudioProfile::default();
        profile.registers[regs::SGC as usize].observe(0x81);
        profile.registers[regs::SGC as usize].observe(0x82);
        assert_eq!(profile.registers[regs::SGC as usize].writes, 2);
        assert_eq!(profile.registers[regs::SGC as usize].distinct_values(), 2);

        let mut ram = [0; gc_core::bus::RAM_SIZE];
        ram[regs::SGC as usize] = 0x88;
        profile.observe_write(
            AudioWrite {
                addr: regs::SGDA,
                value: 0x40,
                cycle: 100,
                pc: 0x1234,
                code_source: "Cart1".to_owned(),
                code_offset: 0x1234,
                rr2_source: "Cart1".to_owned(),
                rr2_offset: 0x3456,
            },
            &ram,
        );
        profile.observe_write(
            AudioWrite {
                addr: regs::SGDA,
                value: 0x80,
                cycle: 200,
                pc: 0x1234,
                code_source: "Cart1".to_owned(),
                code_offset: 0x1234,
                rr2_source: "Cart1".to_owned(),
                rr2_offset: 0x3457,
            },
            &ram,
        );
        assert_eq!(profile.direct_dac_writes, 2);
        assert_eq!(profile.dac_interval_count, 1);
        assert_eq!(profile.dac_interval_total, 100);
        assert_eq!(profile.dac_interval_min, Some(100));
        assert_eq!(profile.dac_interval_max, Some(100));

        let mut writer = DacWriterStats::default();
        for (pointer, value) in [(100, 0x11), (100, 0x22), (101, 0x22), (105, 0xFF)] {
            writer.observe(pointer, value);
        }
        assert_eq!(writer.same_pointer, 1);
        assert_eq!(writer.next_byte_pointer, 1);
        assert_eq!(writer.other_pointer, 1);
        assert_eq!(writer.source_min, Some(100));
        assert_eq!(writer.source_max, Some(105));
        assert_eq!(writer.output_min, Some(0x11));
        assert_eq!(writer.output_max, Some(0xFF));
        assert_eq!(
            writer
                .output_values
                .iter()
                .map(|bits| bits.count_ones())
                .sum::<u32>(),
            3
        );
    }
}
