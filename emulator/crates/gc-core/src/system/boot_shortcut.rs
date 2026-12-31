//! A shortcut through the BIOS boot that a frontend arms after power-on, so
//! the BIOS starts the cartridge without its intro and menu.
//!
//! The core knows no BIOS: the redirects (where in the kernel ROM, what to
//! write, where to continue) come from outside, as `gc_enhance::direct_launch`
//! has them for the BIOS it knows. The BIOS still does its own start-up and
//! its own cartridge launch; a redirect only moves it from one of its
//! routines to another.

use super::{LaunchState, System};
use crate::bus::{BankSource, RAM_SIZE};

/// First address of the general on-chip RAM (after the register area).
const GENERAL_RAM: u16 = 0x0080;

/// One jump inside the BIOS, taken once when the CPU is about to execute the
/// kernel instruction at `at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootRedirect {
    /// Kernel ROM offset of the instruction that is not executed.
    pub at: u32,
    /// General on-chip RAM bytes (`0080`-`03FF`) written first.
    pub pokes: &'static [(u16, u8)],
    /// CPU address execution continues at, in the bank mapped there.
    pub to: u16,
}

/// The redirects armed for this boot and which of them were taken.
#[derive(Debug, Clone, Copy)]
pub(super) struct ArmedShortcut {
    redirects: &'static [BootRedirect],
    /// Bit `n`: `redirects[n]` was taken.
    taken: u32,
}

impl System {
    /// Arms `redirects` for the boot in progress. Each is taken at most once;
    /// all are dropped when the BIOS hands over to a cartridge, at power-on,
    /// at reset and when a save state is loaded. At most 32 are used.
    pub fn arm_boot_shortcut(&mut self, redirects: &'static [BootRedirect]) {
        self.boot_shortcut = (!redirects.is_empty()).then_some(ArmedShortcut {
            redirects,
            taken: 0,
        });
    }

    /// Whether redirects are still armed: some are yet to be taken.
    pub fn boot_shortcut_armed(&self) -> bool {
        self.boot_shortcut.is_some()
    }

    /// Drops the armed redirects: the BIOS carries on as it would by itself.
    pub fn disarm_boot_shortcut(&mut self) {
        self.boot_shortcut = None;
    }

    /// Before a CPU step while the BIOS owns the machine: takes the armed
    /// redirect for the kernel instruction at PC, if there is one.
    #[inline(never)]
    pub(super) fn take_boot_redirect(&mut self) {
        debug_assert!(self.machine.launch != LaunchState::Launched);
        let Some(armed) = &mut self.boot_shortcut else {
            return;
        };
        let pc = self.machine.cpu.pc;
        if !(0x2000..0xA000).contains(&pc) {
            return;
        }
        let bank = self.machine.bus.banks[usize::from((pc - 0x2000) >> 13)];
        if bank.source != BankSource::Kernel {
            return;
        }
        let at = bank.offset + u32::from(pc & 0x1FFF);
        let Some(index) = armed
            .redirects
            .iter()
            .take(32)
            .enumerate()
            .position(|(n, redirect)| redirect.at == at && armed.taken & (1 << n) == 0)
        else {
            return;
        };
        armed.taken |= 1 << index;
        let redirect = armed.redirects[index];
        for &(address, value) in redirect.pokes {
            if address >= GENERAL_RAM
                && let Some(byte) = self.machine.bus.ram.get_mut(usize::from(address))
            {
                *byte = value;
            }
        }
        debug_assert!(
            redirect
                .pokes
                .iter()
                .all(|&(address, _)| { address >= GENERAL_RAM && usize::from(address) < RAM_SIZE })
        );
        self.machine.cpu.pc = redirect.to;
        let all = armed.redirects.len().min(32);
        if armed.taken.count_ones() as usize == all {
            self.boot_shortcut = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::{INTERNAL_SIZE, KERNEL_SIZE};
    use crate::bus::Bank;
    use crate::{Bios, Cart};

    /// A machine whose ROMs are all `clr r0` (two zero bytes), with a cart.
    fn system() -> System {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::new(bios);
        system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
        system
    }

    /// A redirect from CPU address `2100` (in the kernel bank mapped there)
    /// to `3000`, writing two RAM bytes.
    fn redirects(system: &System) -> &'static [BootRedirect] {
        let bank = system.bus().banks()[0];
        assert_eq!(bank.source, BankSource::Kernel);
        Box::leak(Box::new([BootRedirect {
            at: bank.offset + 0x100,
            pokes: &[(0x0168, 4), (0x03FF, 0x5A)],
            to: 0x3000,
        }]))
    }

    #[test]
    fn a_redirect_is_taken_once_at_its_kernel_instruction() {
        let mut system = system();
        system.arm_boot_shortcut(redirects(&system));
        system.cpu_mut().pc = 0x20FE;
        system.step();
        assert_eq!(system.cpu().pc, 0x2100, "not taken before its address");
        assert_eq!(system.bus().ram()[0x0168], 0);
        system.step();
        assert_eq!(
            system.cpu().pc,
            0x3002,
            "the instruction at 3000 ran instead"
        );
        assert_eq!(system.bus().ram()[0x0168], 4);
        assert_eq!(system.bus().ram()[0x03FF], 0x5A);

        system.bus_mut().ram_mut()[0x0168] = 0;
        system.cpu_mut().pc = 0x2100;
        system.step();
        assert_eq!(system.cpu().pc, 0x2102, "taken only once");
        assert_eq!(system.bus().ram()[0x0168], 0);
        assert!(!system.boot_shortcut_armed(), "nothing left to take");
    }

    #[test]
    fn cartridge_code_at_the_same_address_is_left_alone() {
        let mut system = system();
        let redirects = redirects(&system);
        system.arm_boot_shortcut(redirects);
        system.bus_mut().banks_mut()[0] = Bank {
            source: BankSource::Cart(0),
            offset: redirects[0].at - 0x100,
        };
        system.cpu_mut().pc = 0x2100;
        system.step();
        assert_eq!(system.cpu().pc, 0x2102);
    }

    #[test]
    fn the_hand_over_power_on_reset_and_a_loaded_state_disarm() {
        let mut system = system();
        let redirects = redirects(&system);
        let state = system.save_state();

        // The BIOS runs off the end of its bank into the cartridge's.
        system.arm_boot_shortcut(redirects);
        system.bus_mut().banks_mut()[1] = Bank {
            source: BankSource::Cart(0),
            offset: 0,
        };
        system.cpu_mut().pc = 0x3FFE;
        system.step();
        assert_eq!(system.cpu().pc, 0x4000);
        assert!(!system.boot_shortcut_armed(), "hand-over");

        system.arm_boot_shortcut(redirects);
        system.power_on();
        assert!(!system.boot_shortcut_armed(), "power-on");
        system.arm_boot_shortcut(redirects);
        system.reset();
        assert!(!system.boot_shortcut_armed(), "reset");
        system.arm_boot_shortcut(redirects);
        system.load_state(&state).unwrap();
        assert!(!system.boot_shortcut_armed(), "loaded state");

        system.arm_boot_shortcut(&[]);
        assert!(!system.boot_shortcut_armed(), "nothing to arm");
    }
}
