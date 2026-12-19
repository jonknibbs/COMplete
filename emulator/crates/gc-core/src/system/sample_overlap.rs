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

impl System {
    /// After a CPU step, with overlap on: a cut-off becomes a ghost, and an
    /// explicit stop or pause ends the ghosts.
    pub(super) fn sample_overlap_hook(&mut self, info: &StepInfo) {
        if info.halted {
            return;
        }
        match self.machine.cpu.last_pc {
            CUT_PC if self.runs_bios_code(1, CUT_BANK, CUT_CODE) => {
                if let Some(cut) = self.sample_cut() {
                    self.machine.bus.audio.add_ghost(cut);
                }
            }
            CONTROL_PC
                if self.runs_bios_code(0, CONTROL_BANK, CONTROL_CODE)
                    && matches!(self.machine.cpu.r(0) & 3, 0 | 2) =>
            {
                self.machine.bus.audio.stop_ghosts();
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

    /// The sample player's state, read before the stop routine runs: the
    /// rest of the sample, where the decoder is in it and the DAC's levels.
    /// `None` when nothing audible would be left.
    pub(crate) fn sample_cut(&self) -> Option<Cut> {
        let bus = &self.machine.bus;
        let r = |n: usize| self.machine.cpu.reg_ram[STREAMER_REGISTERS + n];
        let word = |n: usize| u16::from(r(n)) << 8 | u16::from(r(n + 1));
        let (pointer, bank, end, end_bank) = (word(2), r(4), word(6), r(8));
        let control = bus.ram[regs::SGC as usize];
        if !bus.audio.dac_heard(control) || !(WINDOW..0x8000).contains(&pointer) {
            return None;
        }
        let start = (usize::from(bank) << 13) + usize::from(pointer - WINDOW);
        let end = (usize::from(end_bank) << 13).checked_add(usize::from(end.checked_sub(WINDOW)?))?;
        let len = end.checked_sub(start).filter(|&len| len > 0)?.min(MAX_GHOST_BYTES);
        let data = bus.rom_bytes(bank, u32::from(pointer - WINDOW), len)?.to_vec();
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
