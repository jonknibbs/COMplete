//! Where the Tiger BIOS sample player cuts a sample off or is told to stop,
//! for overlapping samples ([`crate::audio::overlap`]). Every game whose
//! samples go through BIOS service 33 is covered, whether the BIOS's
//! streamer plays them or the cart's copy of it does: they share the
//! streamer's state (register bank `38`, `$A8`, `$B0`) and step table. The
//! hooks only read the machine.

use super::System;
use crate::audio::overlap::{Cut, MAX_GHOST_BYTES, STEP_TABLE_SIZE};
use crate::bus::BankSource;
use crate::cpu::StepInfo;
use crate::regs;

/// Service 33 (`k05:435B`) calls the stop routine here only when a sample
/// is busy (`bbc $A8,#0` skips it otherwise): `call $2398` at `k05:4362`.
const CUT_PC: u16 = 0x4362;
const CUT_BANK: u32 = 5 << 13;
const CUT_CODE: (usize, [u8; 6]) = (0xA35F, [0x80, 0xA8, 0x03, 0x49, 0x23, 0x98]);
/// Service 34 (sound control) at `k02:23D5`: `r0 & 3` 0 stops the sample, 2
/// pauses it.
const CONTROL_PC: u16 = 0x23D5;
const CONTROL_BANK: u32 = 2 << 13;
const CONTROL_CODE: (usize, [u8; 6]) = (0x43D5, [0x4E, 0x02, 0x00, 0x4E, 0x41, 0xA8]);
/// The BIOS streamer's output and decode (`k02:358E`), whose step table
/// the carts' copies use too.
const STREAMER_CODE: (usize, [u8; 6]) = (0x558E, [0x48, 0xB0, 0x4E, 0x82, 0xA8, 0x10]);
const STEP_TABLE: usize = 0x56D4;
/// The streamer's registers: `r1` step context, `rr2` data pointer in the
/// MMU3 window and `r4` its bank, `rr6`/`r8` the end.
const STREAMER_REGISTERS: usize = 0x38;
const BUSY_FLAGS: usize = 0xA8;
const NEXT_LEVEL: usize = 0xB0;
const WINDOW: u16 = 0x6000;
/// A cut within this much of a sample's start (20 ms at 8 kHz, two outputs
/// a byte) by a request for the same sample restarts it: a game asking for
/// one sound twice at once (both fighters' hit checks, say) would otherwise
/// hear it doubled, a few milliseconds apart.
const RESTART_BYTES: usize = 80;

impl System {
    /// After a CPU step, with overlap on: a cut-off becomes a ghost, and an
    /// explicit stop or pause ends the ghosts.
    #[inline(never)]
    pub(super) fn sample_overlap_hook(&mut self, info: &StepInfo) {
        if info.halted {
            return;
        }
        match self.machine.cpu.last_pc {
            CUT_PC if self.runs_bios_code(1, CUT_BANK, CUT_CODE) && !self.restarts_sample() => {
                if let Some(cut) = self.sample_cut() {
                    let bus = &mut self.machine.bus;
                    bus.audio.before_change(&bus.ram);
                    bus.audio.add_ghost(cut);
                }
            }
            CONTROL_PC
                if self.runs_bios_code(0, CONTROL_BANK, CONTROL_CODE)
                    && matches!(self.machine.cpu.r(0) & 3, 0 | 2) =>
            {
                let bus = &mut self.machine.bus;
                bus.audio.before_change(&bus.ram);
                bus.audio.stop_ghosts();
            }
            _ => {}
        }
    }

    /// Whether `window` maps the kernel bank at `offset` and the kernel is the
    /// Tiger BIOS's player (checked by its code, not just its addresses).
    fn runs_bios_code(&self, window: usize, offset: u32, code: (usize, [u8; 6])) -> bool {
        let bank = self.machine.bus.banks[window];
        let kernel = &self.machine.bus.bios.kernel;
        let matches = |(at, bytes): (usize, [u8; 6])| kernel.get(at..at + 6) == Some(&bytes[..]);
        bank.source == BankSource::Kernel
            && bank.offset == offset
            && matches(code)
            && matches(STREAMER_CODE)
    }

    /// Where the playing sample is and where it ends, as file offsets in the
    /// linear bank space (`bank << 13`); `None` when its pointer is not in
    /// the window.
    fn playing_sample(&self) -> Option<(usize, usize)> {
        let r = |n: usize| self.machine.cpu.reg_ram[STREAMER_REGISTERS + n];
        let word = |n: usize| u16::from(r(n)) << 8 | u16::from(r(n + 1));
        let (pointer, bank, end, end_bank) = (word(2), r(4), word(6), r(8));
        if !(WINDOW..0x8000).contains(&pointer) {
            return None;
        }
        let at = (usize::from(bank) << 13) + usize::from(pointer - WINDOW);
        let end = (usize::from(end_bank) << 13).checked_add(usize::from(end.checked_sub(WINDOW)?))?;
        Some((at, end))
    }

    /// Whether the request service 33 is starting (its caller's `r1:rr2`:
    /// bank bits and address of a 3-byte header, a bank count and a length)
    /// is the playing sample, cut within [`RESTART_BYTES`] of its start.
    /// The data start and end follow the BIOS's own sums (`k05:4365`).
    fn restarts_sample(&self) -> bool {
        let cpu = &self.machine.cpu;
        let bank = cpu.r(1) << 3 | cpu.r(2) >> 5;
        let offset = usize::from(cpu.r(2) & 0x1F) << 8 | usize::from(cpu.r(3));
        let Some(&[banks, high, low]) = self.machine.bus.rom_bytes(bank, offset as u32, 3) else {
            return false;
        };
        let start = (usize::from(bank) << 13) + ((offset + 3) & 0x1FFF);
        let end = start + (usize::from(banks) << 13) + (usize::from(high) << 8 | usize::from(low));
        self.playing_sample().is_some_and(|(at, cut_end)| {
            cut_end == end && at.checked_sub(start).is_some_and(|played| played < RESTART_BYTES)
        })
    }

    /// The sample player's state, read before the stop routine runs: the
    /// rest of the sample, where the decoder is in it and the DAC's levels.
    /// `None` when nothing audible would be left.
    pub(crate) fn sample_cut(&self) -> Option<Cut> {
        let bus = &self.machine.bus;
        let r = |n: usize| self.machine.cpu.reg_ram[STREAMER_REGISTERS + n];
        if !bus.audio.dac_heard(bus.ram[regs::SGC as usize]) {
            return None;
        }
        let (start, end) = self.playing_sample()?;
        let len = end.checked_sub(start).filter(|&len| len > 0)?.min(MAX_GHOST_BYTES);
        let (bank, offset) = (r(4), start & 0x1FFF);
        let data = bus.rom_bytes(bank, offset as u32, len)?.to_vec();
        let mut table = Box::new([0; STEP_TABLE_SIZE]);
        table.copy_from_slice(bus.bios.kernel.get(STEP_TABLE..STEP_TABLE + STEP_TABLE_SIZE)?);
        Some(Cut {
            data,
            high: bus.ram[BUSY_FLAGS] & 0x04 != 0,
            shown: bus.ram[regs::SGDA as usize],
            level: bus.ram[NEXT_LEVEL],
            context: r(1),
            timer_units: bus.timer_interrupt_units(1),
            table,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::overlap::Overlap;
    use crate::{Bios, System};

    fn tiger_bios() -> Option<Bios> {
        let dir = crate::bios::default_rom_dir()?;
        let bios = Bios::find_in_dir(&dir).ok()?;
        bios.info().kernel_known().then_some(bios)
    }

    /// A request for the sample that has only just started is a restart,
    /// not a cut: no ghost doubles it. Later in the sample, or for another
    /// sample, it is a cut.
    #[test]
    fn a_request_for_the_sample_just_started_is_a_restart() {
        use crate::bios::{INTERNAL_SIZE, KERNEL_SIZE};
        // A 0x100-byte sample whose header is at kernel bank 3, offset 0x100.
        let mut kernel = vec![0; KERNEL_SIZE];
        kernel[(3 << 13) + 0x100..][..3].copy_from_slice(&[0x00, 0x01, 0x00]);
        let bios = Bios::from_bytes(&vec![0; INTERNAL_SIZE], &kernel).unwrap();
        let mut system = System::new(bios);
        let cpu = &mut system.machine.cpu;
        // The request: bank 3, address 0x0100 (r1:rr2 = 00:6100 as packed).
        for (n, value) in [(1, 0x00), (2, 0x61), (3, 0x00)] {
            cpu.set_r(n, value);
        }
        let mut playing = |at: u16, end: u16| {
            let regs = &mut system.machine.cpu.reg_ram[STREAMER_REGISTERS..];
            regs[2..4].copy_from_slice(&(WINDOW + at).to_be_bytes());
            regs[4] = 3;
            regs[6..8].copy_from_slice(&(WINDOW + end).to_be_bytes());
            regs[8] = 3;
            system.restarts_sample()
        };
        assert!(playing(0x103 + 10, 0x203), "just started");
        assert!(!playing(0x103 + RESTART_BYTES as u16, 0x203), "heard for 20 ms");
        assert!(!playing(0x103 + 10, 0x300), "another sample");
    }

    /// The ghost of a sample decodes exactly what the real player goes on
    /// to output: the BIOS boot speech, snapshotted mid-word (outside any
    /// interrupt handler, as at a real cut-off) and left to play.
    #[test]
    fn a_ghost_matches_the_player_it_continues() {
        let Some(bios) = tiger_bios() else {
            eprintln!("skipping: no Tiger BIOS");
            return;
        };
        let mut system = System::new(bios);
        system.set_write_watches(vec![(regs::SGDA, regs::SGDA)]);
        let mut writes = 0;
        let cut = loop {
            assert!(system.cycles() < crate::system::CPU_HZ * 4, "the boot speech did not play");
            system.step();
            if system.take_watch_hit().is_some()
                && system.machine.bus.ram[BUSY_FLAGS] & 1 != 0
            {
                writes += 1;
            }
            if writes > 2_000 && system.machine.cpu.irq_depth == 0 {
                break system.sample_cut().expect("a sample is playing");
            }
        };
        let expected = Overlap::outputs(cut);
        assert!(expected.len() > 1_000, "{} outputs left", expected.len());
        let mut played = Vec::new();
        while played.len() < expected.len() {
            system.step();
            if let Some(hit) = system.take_watch_hit() {
                played.push(hit.value);
            }
        }
        assert_eq!(played, expected);
    }
}
