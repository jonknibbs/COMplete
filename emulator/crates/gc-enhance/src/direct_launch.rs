//! Direct cartridge launch: the BIOS boot without its intro and without a
//! wait on its menu. [`arm`] sets it up on a machine that was just powered
//! on, in the way its BIOS allows.
//!
//! **The original BIOS** is redirected inside its own code
//! ([`gc_core::System::arm_boot_shortcut`]). It does its whole power-on
//! start-up as usual (ports, RAM, the store check and its keep-or-clear
//! prompt, the power-on init message to each cart) and sets up its menu. Two
//! things are left out: the intro it would start on entering its main loop,
//! and the wait for a touch. Instead the menu behaves as if the Cartridge
//! icon had been touched the moment it came up. From there the BIOS launches
//! the cartridge itself: it detects the carts again, sends the second init
//! message, shows its cartridge-start screen and sends the start message, so
//! the cart finds the machine exactly as after a launch from the menu.
//! Addresses are from `docs/bios-map.md` (sections 2 and 4).
//!
//! **The COMplete open BIOS** has two settings for this in battery RAM, for
//! emulators and tools (its guide, "Starting a cartridge straight away"):
//! start with the cartridge in slot 1, and no intro. They are switched on
//! for the boot, and [`DirectLaunch::finish`] puts the player's own back.

use gc_core::bus::EXT_RAM_SIZE;
use gc_core::System;
use gc_core::bios::Bios;
use gc_core::system::BootRedirect;

/// Kernel RAM byte holding the application the menu is starting.
const ACTIVE_APP: u16 = 0x0168;
/// The Cartridge application's id.
const CARTRIDGE_APP: u8 = 4;

/// Kernel bank 2 is mapped at `2000`, so its code at CPU address `a` is at
/// kernel ROM offset `a + 0x2000`.
const fn bank2(address: u16) -> u32 {
    address as u32 + 0x2000
}

/// For the original BIOS:
///
/// - `2413`, the main loop's entry, calls the routine that starts the intro
///   and then sets up the menu at `2416`: go straight to `2416`.
/// - `241E` is where the menu waits for its next event. On a touch inside an
///   icon it stores the application's id and continues at `256B`, which
///   starts the icon's launch animation and, when that ends, the
///   application: do the same for Cartridge, the first time it gets there.
const ORIGINAL_BIOS: &[BootRedirect] = &[
    BootRedirect {
        at: bank2(0x2413),
        pokes: &[],
        to: 0x2416,
    },
    BootRedirect {
        at: bank2(0x241E),
        pokes: &[(ACTIVE_APP, CARTRIDGE_APP)],
        to: 0x256B,
    },
];

/// Every release of the open BIOS starts kernel bank 2 with its name, where
/// the original has Tiger's copyright line.
const OPEN_BIOS_NAME: &[u8] = b"COMplete\0";
const OPEN_BIOS_NAME_AT: usize = 0x4000;

/// The open BIOS's settings: 8 bytes of battery RAM at `FFF0`.
const SETTINGS: usize = 0xFFF0 - 0xE000;
const SETTINGS_LEN: usize = 8;
/// A settings block the BIOS accepts starts with this mark; the rest at
/// zero are its defaults.
const SETTINGS_MARK: [u8; 2] = *b"OB";
/// Offset of "Start with": 1 is the cartridge in slot 1.
const START_WITH: usize = 2;
/// Offset of the intro switch: 1 is no intro.
const NO_INTRO: usize = 6;

fn is_open_bios(bios: &Bios) -> bool {
    bios.kernel[OPEN_BIOS_NAME_AT..].starts_with(OPEN_BIOS_NAME)
}

/// A direct launch in progress. Call [`Self::finish`] when the BIOS has
/// handed over to the cartridge, or when the launch is abandoned.
#[derive(Debug)]
pub struct DirectLaunch {
    /// The open BIOS's settings to put back.
    settings: Option<[u8; SETTINGS_LEN]>,
}

/// Sets up a direct launch on `system`, just powered on with a cartridge in
/// slot 1. `None`, with nothing changed, for a BIOS that is neither the
/// original nor the open BIOS (a frontend then selects Cartridge on its
/// menu).
pub fn arm(system: &mut System) -> Option<DirectLaunch> {
    let bios = system.bus().bios();
    if is_open_bios(bios) {
        let mut ram = *system.ext_ram();
        let block = &mut ram[SETTINGS..SETTINGS + SETTINGS_LEN];
        if block[..2] != SETTINGS_MARK {
            block.fill(0);
            block[..2].copy_from_slice(&SETTINGS_MARK);
        }
        let mut settings = [0; SETTINGS_LEN];
        settings.copy_from_slice(block);
        block[START_WITH] = 1;
        block[NO_INTRO] = 1;
        system.load_ext_ram(&ram);
        return Some(DirectLaunch {
            settings: Some(settings),
        });
    }
    let info = bios.info();
    if info.internal_known() && info.kernel_known() {
        system.arm_boot_shortcut(ORIGINAL_BIOS);
        return Some(DirectLaunch { settings: None });
    }
    None
}

impl DirectLaunch {
    /// Ends the launch: the BIOS is left as the player has it. On the open
    /// BIOS the two settings go back to what they were, unless it has
    /// rewritten its settings since (the player changed one).
    pub fn finish(self, system: &mut System) {
        system.disarm_boot_shortcut();
        let mut ram = *system.ext_ram();
        if self.put_settings_back(&mut ram) {
            system.load_ext_ram(&ram);
        }
    }

    /// Makes `ram`, battery RAM taken during the launch, what the player has:
    /// see [`Self::finish`]. Returns whether that changed it.
    pub fn put_settings_back(&self, ram: &mut [u8; EXT_RAM_SIZE]) -> bool {
        let Some(settings) = self.settings else {
            return false;
        };
        let mut armed = settings;
        armed[START_WITH] = 1;
        armed[NO_INTRO] = 1;
        let block = &mut ram[SETTINGS..SETTINGS + SETTINGS_LEN];
        let launching = block == armed;
        if launching {
            block.copy_from_slice(&settings);
        }
        launching
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::bios::{INTERNAL_SIZE, KERNEL_SIZE};

    fn open_bios_system() -> System {
        let mut kernel = vec![0xFF; KERNEL_SIZE];
        kernel[OPEN_BIOS_NAME_AT..OPEN_BIOS_NAME_AT + OPEN_BIOS_NAME.len()]
            .copy_from_slice(OPEN_BIOS_NAME);
        System::new(Bios::from_bytes(&[0xFF; INTERNAL_SIZE], &kernel).unwrap())
    }

    fn settings(system: &System) -> [u8; SETTINGS_LEN] {
        system.ext_ram()[SETTINGS..SETTINGS + SETTINGS_LEN]
            .try_into()
            .unwrap()
    }

    fn set(system: &mut System, block: [u8; SETTINGS_LEN]) {
        let mut ram = *system.ext_ram();
        ram[SETTINGS..SETTINGS + SETTINGS_LEN].copy_from_slice(&block);
        system.load_ext_ram(&ram);
    }

    #[test]
    fn an_unknown_bios_is_left_alone() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::new(bios);
        let before = *system.ext_ram();
        assert!(arm(&mut system).is_none());
        assert!(!system.boot_shortcut_armed());
        assert_eq!(*system.ext_ram(), before);
    }

    #[test]
    fn the_open_bios_gets_its_two_settings_for_the_boot_only() {
        // The player's own settings, with the menu and the intro on.
        let own = [b'O', b'B', 0, 2, 1, 1, 0, 3];
        let mut system = open_bios_system();
        set(&mut system, own);
        let launch = arm(&mut system).unwrap();
        assert_eq!(settings(&system), [b'O', b'B', 1, 2, 1, 1, 1, 3]);
        assert!(!system.boot_shortcut_armed(), "no redirects in its code");
        let mut copy = *system.ext_ram();
        assert!(launch.put_settings_back(&mut copy));
        assert_eq!(copy[SETTINGS..SETTINGS + SETTINGS_LEN], own);
        launch.finish(&mut system);
        assert_eq!(settings(&system), own);

        // Blank battery RAM: the block the BIOS would write itself is left.
        let mut system = open_bios_system();
        let launch = arm(&mut system).unwrap();
        assert_eq!(settings(&system), [b'O', b'B', 1, 0, 0, 0, 1, 0]);
        launch.finish(&mut system);
        assert_eq!(settings(&system), [b'O', b'B', 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn settings_the_open_bios_rewrote_meanwhile_are_kept() {
        let mut system = open_bios_system();
        let launch = arm(&mut system).unwrap();
        let changed = [b'O', b'B', 1, 1, 0, 0, 1, 0];
        set(&mut system, changed);
        launch.finish(&mut system);
        assert_eq!(settings(&system), changed);
    }
}
