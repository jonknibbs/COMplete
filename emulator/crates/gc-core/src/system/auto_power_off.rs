//! The host option that keeps the console from switching itself off when
//! nobody touches it.
//!
//! Two things switch an idle console off:
//! * the BIOS's own countdown, which the option holds with a kernel freeze;
//! * a homebrew game's own idle timer, which ends by jumping to the BIOS
//!   power-off routine. Such games first check that the routine is there (the
//!   COMplete open BIOS has none at that address) and carry on when it isn't,
//!   so the option makes that check fail. Power still switches these games
//!   off: the check passes for a short while after the key is down.

use super::{Freeze, FreezeAt, System};
use crate::bus::button;

// These addresses are specific to the verified BIOS pair.
pub(super) const COUNTER: u16 = 0x012F;
pub(super) const COUNTER_RESET: u8 = 0x5A;
pub(super) const COUNTER_READ: u32 = 0x0B234;

/// Vblanks after Power was last down in which a game may still switch the
/// console off. A slow game can act on a short press several frames later.
const POWER_KEY_FRAMES: u8 = 60;

/// The option and what it needs to know; not machine state.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct AutoPowerOff {
    pub(super) disabled: bool,
    /// The BIOS is the verified pair.
    pub(super) supported: bool,
    /// Vblanks left of [`POWER_KEY_FRAMES`].
    power_key_frames: u8,
}

impl AutoPowerOff {
    pub(super) fn new(supported: bool) -> Self {
        AutoPowerOff {
            supported,
            ..Self::default()
        }
    }

    fn active(&self) -> bool {
        self.disabled && self.supported
    }

    /// Refreshes the inactivity countdown just before the shared BIOS routine
    /// reads and decrements it, including during cartridge gameplay.
    pub(super) fn freeze(&self) -> Option<Freeze> {
        self.active().then_some(Freeze {
            at: FreezeAt::Kernel(COUNTER_READ),
            address: COUNTER,
            value: COUNTER_RESET,
        })
    }
}

impl System {
    /// Whether BIOS auto power-off is disabled for this machine.
    pub fn auto_power_off_disabled(&self) -> bool {
        self.auto_power_off.disabled
    }

    /// Whether this BIOS is verified for auto-power-off control.
    pub fn auto_power_off_disable_supported(&self) -> bool {
        self.auto_power_off.supported
    }

    /// Keeps the console on when it is left idle, with the known BIOS: neither
    /// the BIOS nor a homebrew game's own idle timer switches it off. This
    /// host setting survives resets and save-state loads.
    pub fn set_auto_power_off_disabled(&mut self, disabled: bool) {
        self.auto_power_off.disabled = disabled;
        self.refresh_freezes();
        self.update_power_off_hidden();
    }

    /// At each vblank: notes whether Power is down.
    pub(super) fn track_power_key(&mut self) {
        let option = &mut self.auto_power_off;
        if self.machine.bus.input.buttons & button::POWER != 0 {
            option.power_key_frames = POWER_KEY_FRAMES;
        } else {
            option.power_key_frames = option.power_key_frames.saturating_sub(1);
        }
        self.update_power_off_hidden();
    }

    fn update_power_off_hidden(&mut self) {
        let option = self.auto_power_off;
        self.machine.bus.power_off_hidden = option.active() && option.power_key_frames == 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::{INTERNAL_SIZE, KERNEL_SIZE};
    use crate::bus::{Bank, BankSource};
    use crate::cpu::Bus;
    use crate::Bios;

    /// A console whose BIOS has the power-off routine's first bytes, mapped
    /// where games look for it.
    fn console() -> System {
        let mut kernel = vec![0; KERNEL_SIZE];
        kernel[0x46C5..0x46C9].copy_from_slice(&[0x00, 0x00, 0x39, 0x80]);
        let mut system = System::new(Bios::from_bytes(&[0; INTERNAL_SIZE], &kernel).unwrap());
        system.auto_power_off.supported = true;
        system.machine.bus.banks[0] = Bank {
            source: BankSource::Kernel,
            offset: 0x4000,
        };
        system
    }

    /// The check homebrew makes before it jumps to the routine.
    fn game_finds_power_off(system: &mut System) -> bool {
        let bus = &mut system.machine.bus;
        [0x26C5, 0x26C6, 0x26C7, 0x26C8].map(|addr| bus.read(addr)) == [0x00, 0x00, 0x39, 0x80]
    }

    #[test]
    fn an_idle_game_does_not_find_the_power_off_routine() {
        let mut system = console();
        assert!(game_finds_power_off(&mut system));
        system.set_auto_power_off_disabled(true);
        assert!(!game_finds_power_off(&mut system));
        // `mov r0, #0` in place of `clr r0`: the BIOS's own power-off still works.
        assert_eq!(system.machine.bus.read(0x26C5), 0xC0);
        assert_eq!(system.machine.bus.read(0x26C6), 0x00);
        system.set_auto_power_off_disabled(false);
        assert!(game_finds_power_off(&mut system));
    }

    #[test]
    fn the_power_key_still_switches_a_game_off() {
        let mut system = console();
        system.set_auto_power_off_disabled(true);
        system.input_mut().buttons = button::POWER;
        assert!(game_finds_power_off(&mut system), "at once, before a vblank");
        system.track_power_key();
        assert!(game_finds_power_off(&mut system));
        system.input_mut().buttons = 0;
        for _ in 1..POWER_KEY_FRAMES {
            system.track_power_key();
            assert!(game_finds_power_off(&mut system));
        }
        system.track_power_key();
        assert!(!game_finds_power_off(&mut system));
    }

    #[test]
    fn only_the_routine_in_the_verified_bios_is_hidden() {
        let mut system = console();
        system.set_auto_power_off_disabled(true);
        // The same address with another bank mapped there.
        system.machine.bus.banks[0].offset = 0x8000;
        assert_eq!(system.machine.bus.read(0x26C5), 0);
        // An unknown BIOS.
        let mut system = console();
        system.auto_power_off.supported = false;
        system.set_auto_power_off_disabled(true);
        assert!(game_finds_power_off(&mut system));
    }
}
